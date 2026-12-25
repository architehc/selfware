#!/usr/bin/env python3
"""Stdlib-only unit tests for `scripts/verify_mobile_artifact_bound_evidence.py` (`P1 #9` / `MS8`).

100% Python 3.9+ standard library only (`python3 -m venv --without-pip` safe, zero f-string backslashes).
"""

from __future__ import annotations

import ast
import contextlib
import copy
import hashlib
import io
import json
import os
import pathlib
import re
import shlex
import shutil
import struct
import sys
import tempfile
import unittest
import zipfile
from typing import Any, Dict

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_mobile_artifact_bound_evidence as vma  # noqa: E402


def _make_synthetic_repo(root: pathlib.Path, *, pkg_ios_ver: int = 17) -> None:
    """Populate a minimal synthetic repository tree matching all `v0.9.25` contracts."""
    (root / "Cargo.toml").write_text(
        '[package]\nname = "selfware"\nversion = "0.9.25"\nedition = "2021"\n',
        encoding="utf-8",
    )
    mobile_cargo = root / "crates" / "selfware-mobile" / "Cargo.toml"
    mobile_cargo.parent.mkdir(parents=True, exist_ok=True)
    mobile_cargo.write_text(
        '[package]\nname = "selfware-mobile"\nversion = "0.9.25"\nedition = "2021"\n',
        encoding="utf-8",
    )

    c_hdr = (
        "/* Comment mentioning sw_mobile_fake_in_comment(void) must be ignored */\n"
        "// Line comment sw_mobile_line_comment(void)\n"
        "void* sw_mobile_init(const char* dir);\n"
        "void sw_mobile_destroy(void* h);\n"
        "char* sw_mobile_probe_device_json(void* h);\n"
    )
    c_hdr_path = root / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h"
    ios_hdr_path = (
        root
        / "mobile"
        / "ios"
        / "SelfwareSubstrate"
        / "Sources"
        / "CSelfwareMobile"
        / "include"
        / "c_selfware_mobile.h"
    )
    c_hdr_path.parent.mkdir(parents=True, exist_ok=True)
    ios_hdr_path.parent.mkdir(parents=True, exist_ok=True)
    c_hdr_path.write_text(c_hdr, encoding="utf-8")
    ios_hdr_path.write_text(c_hdr, encoding="utf-8")

    ffi_rs = root / "crates" / "selfware-mobile" / "src" / "ffi.rs"
    ffi_rs.parent.mkdir(parents=True, exist_ok=True)
    ffi_rs.write_text(
        '#[no_mangle]\npub unsafe extern "C" fn sw_mobile_init(_d: *const i8) -> *mut () { std::ptr::null_mut() }\n'
        '#[no_mangle]\npub unsafe extern "C" fn sw_mobile_destroy(_h: *mut ()) {}\n'
        '#[no_mangle]\npub extern "C" fn sw_mobile_probe_device_json(_h: *mut ()) -> *mut i8 { std::ptr::null_mut() }\n',
        encoding="utf-8",
    )

    jni_c = (
        root
        / "mobile"
        / "android"
        / "SelfwareSubstrate"
        / "app"
        / "src"
        / "main"
        / "cpp"
        / "selfware_jni.c"
    )
    jni_c.parent.mkdir(parents=True, exist_ok=True)
    jni_c.write_text(
        "JNIEXPORT jlong JNICALL Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeInit(JNIEnv* e, jclass c) { return 0; }\n"
        "JNIEXPORT void JNICALL\nJava_design_selfware_substrate_bridge_SelfwareCoreJni_nativeDestroy(JNIEnv* e, jclass c, jlong h) {}\n",
        encoding="utf-8",
    )

    gradle_kts = root / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build.gradle.kts"
    gradle_kts.parent.mkdir(parents=True, exist_ok=True)
    gradle_kts.write_text(
        'android {\n    defaultConfig {\n        versionCode = 925\n        versionName = "0.9.25"\n    }\n}\n',
        encoding="utf-8",
    )

    proj_yml = root / "mobile" / "ios" / "SelfwareSubstrateApp" / "project.yml"
    proj_yml.parent.mkdir(parents=True, exist_ok=True)
    proj_yml.write_text(
        'name: SelfwareSubstrate\n'
        'options:\n'
        '  deploymentTarget:\n'
        '    iOS: "17.0"\n'
        'settings:\n'
        '  base:\n'
        '    IPHONEOS_DEPLOYMENT_TARGET: "17.0"\n'
        '    MARKETING_VERSION: "0.9.25"\n'
        'targets:\n'
        '  SelfwareSubstrate:\n'
        '    deploymentTarget: "17.0"\n'
        '  SelfwareSubstrateTests:\n'
        '    deploymentTarget: "17.0"\n',
        encoding="utf-8",
    )

    pkg_swift = root / "mobile" / "ios" / "SelfwareSubstrate" / "Package.swift"
    pkg_swift.parent.mkdir(parents=True, exist_ok=True)
    pkg_swift.write_text(
        f'let package = Package(name: "SelfwareSubstrate", platforms: [.iOS(.v{pkg_ios_ver}), .macOS(.v14)])' + "\n",
        encoding="utf-8",
    )

    readme = root / "mobile" / "README.md"
    readme.parent.mkdir(parents=True, exist_ok=True)
    readme.write_text(
        "# Selfware Mobile Substrate v0.9.25 (iOS 17.0+ & Android 10+)\n\n"
        "Binds to the `3`-symbol C99 ABI and `2` `JNIEXPORT` bridge functions.\n",
        encoding="utf-8",
    )


VALID_TEST_GIT_SHA = "1f803e144c128dbb56d71e79ee42579c617abcbb"
SYNTHETIC_APK_CERT_DER = b"\x30\x82\x01\x0aselfware-mobile-v2-test-x509-der-certificate"


def _u32_prefixed(payload: bytes) -> bytes:
    return struct.pack("<I", len(payload)) + payload


def _build_signed_v2_apk_bytes(cert_der: bytes, payload_tag: bytes) -> bytes:
    """Construct a valid ZIP archive embedding an APK Signature Scheme v2 block for `cert_der`."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_STORED) as zf:
        zf.writestr("AndroidManifest.xml", b"<manifest package='design.selfware.substrate'/>")
        zf.writestr("lib/arm64-v8a/libselfware_mobile.so", b"\x7fELF-arm64-core-" + payload_tag)
        zf.writestr("lib/arm64-v8a/libselfware_mobile_jni.so", b"\x7fELF-arm64-jni-" + payload_tag)
    raw_zip = buf.getvalue()
    eocd_pos = raw_zip.rfind(b"PK\x05\x06")
    cd_offset = struct.unpack_from("<I", raw_zip, eocd_pos + 16)[0]

    digests = _u32_prefixed(_u32_prefixed(struct.pack("<I", 0x0103) + _u32_prefixed(b"\xaa" * 32)))
    certs = _u32_prefixed(_u32_prefixed(cert_der))
    attrs = _u32_prefixed(b"")
    signed_data = _u32_prefixed(digests + certs + attrs)
    sigs = _u32_prefixed(b"")
    pub_key = _u32_prefixed(b"pubkey")
    first_signer = _u32_prefixed(signed_data + sigs + pub_key)
    v2_value = _u32_prefixed(first_signer)

    pair_body = struct.pack("<I", 0x7109871A) + v2_value
    pairs = struct.pack("<Q", len(pair_body)) + pair_body
    size_of_block = len(pairs) + 24
    sig_block = (
        struct.pack("<Q", size_of_block)
        + pairs
        + struct.pack("<Q", size_of_block)
        + b"APK Sig Block 42"
    )
    new_cd_offset = cd_offset + len(sig_block)
    updated_eocd = (
        raw_zip[eocd_pos : eocd_pos + 16]
        + struct.pack("<I", new_cd_offset)
        + raw_zip[eocd_pos + 20 :]
    )
    return raw_zip[:cd_offset] + sig_block + raw_zip[cd_offset:eocd_pos] + updated_eocd


def _make_four_artifacts(base_dir: pathlib.Path) -> Dict[str, pathlib.Path]:
    apk = base_dir / "selfware-substrate-arm64-debug.apk"
    test_apk = base_dir / "selfware-substrate-arm64-debug-androidTest.apk"
    ipa = base_dir / "SelfwareSubstrate.ipa"
    xcfw = base_dir / "SelfwareCore.xcframework"

    apk.write_bytes(_build_signed_v2_apk_bytes(SYNTHETIC_APK_CERT_DER, b"v0.9.25"))
    test_apk.write_bytes(_build_signed_v2_apk_bytes(SYNTHETIC_APK_CERT_DER, b"androidTest-v0.9.25"))
    ipa.write_bytes(b"PK\x03\x04-valid-signed-ios-ipa-payload-v0.9.25")

    (xcfw / "ios-arm64" / "Headers").mkdir(parents=True, exist_ok=True)
    (xcfw / "Info.plist").write_text('<plist version="1.0"></plist>\n', encoding="utf-8")
    (xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(b"!<arch>\nselfware_mobile_arm64_archive")
    (xcfw / "ios-arm64" / "Headers" / "selfware_mobile.h").write_text(
        "void* sw_mobile_init(const char* dir);\n",
        encoding="utf-8",
    )
    return {
        "apk": apk,
        "android_test_apk": test_apk,
        "ipa": ipa,
        "xcframework": xcfw,
    }


def _make_suite_logs(base_dir: pathlib.Path) -> Dict[str, pathlib.Path]:
    logs_dir = base_dir / "suite_logs"
    logs_dir.mkdir(parents=True, exist_ok=True)
    rust_log = logs_dir / "rust_mobile_core.log"
    rust_log.write_text(
        "running 142 tests\n"
        "test engine::k_quants::tests::bench_matvec_batch_q8_0_b8_vs_b1_speedup ... ignored\n"
        "test engine::kv_cache::tests::bench_kv_compression_and_flash_attention_matrix ... ignored\n"
        "test ffi::tests::init_and_destroy_smoke ... ok\n"
        "test result: ok. 140 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 1.12s\n"
        "     Running `target/debug/deps/selfware_ui_oracle-deadbeef`\n"
        "running 0 tests\n"
        "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
        "   Doc-tests selfware_mobile\n"
        "running 0 tests\n"
        "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
        encoding="utf-8",
    )
    android_unit_log = logs_dir / "android_unit_tests.log"
    android_unit_log.write_text(
        "BUILD SUCCESSFUL in 4s\n64 passed (64 total, 0 failed, 0 error, 0 skipped)\n",
        encoding="utf-8",
    )
    android_instr_log = logs_dir / "android_instrumentation.log"
    android_instr_log.write_text(
        "INSTRUMENTATION_STATUS_CODE: 0\nTime: 3.41\nOK (12 tests)\n",
        encoding="utf-8",
    )
    ios_unit_log = logs_dir / "ios_unit_tests.log"
    ios_unit_log.write_text(
        "Test Suite 'All tests' passed.\nExecuted 58 tests, with 0 failures (0 unexpected) in 1.04s\n",
        encoding="utf-8",
    )
    ios_ui_log = logs_dir / "ios_ui_tests.log"
    ios_ui_log.write_text(
        "Test Suite 'SelfwareSubstrateUITests' passed.\nExecuted 9 tests, with 0 failures in 11.2s\n",
        encoding="utf-8",
    )
    return {
        "rust_mobile_core": rust_log,
        "android_unit_tests": android_unit_log,
        "android_instrumentation": android_instr_log,
        "ios_unit_tests": ios_unit_log,
        "ios_ui_tests": ios_ui_log,
    }


def _make_valid_release_receipt(
    arts: Dict[str, pathlib.Path],
    logs: Dict[str, pathlib.Path],
) -> Dict[str, Any]:
    digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}
    apk_cert_sha = hashlib.sha256(SYNTHETIC_APK_CERT_DER).hexdigest()
    log_digests = {k: hashlib.sha256(p.read_bytes()).hexdigest() for k, p in logs.items()}
    return {
        "schema_version": vma.SCHEMA_VERSION,
        "git_sha": VALID_TEST_GIT_SHA,
        "artifacts": {
            "apk": {"sha256": digests["apk"], "signing_cert_sha256": apk_cert_sha},
            "android_test_apk": {"sha256": digests["android_test_apk"]},
            "ipa": {"sha256": digests["ipa"]},
            "xcframework": {"sha256": digests["xcframework"]},
        },
        "browserstack_outcome": "passed",
        "simulator_outcome": "passed",
        "android_tests_passed": True,
        "ios_tests_passed": True,
        "ci_parity_suite_passed": True,
        "suites": {
            "rust_mobile_core": {
                "status": "passed",
                "executed_tests": 140,
                "failed_tests": 0,
                "ignored_tests": 2,
                "explicit_ignored_benchmarks": [
                    "engine::k_quants::tests::bench_matvec_batch_q8_0_b8_vs_b1_speedup",
                    "engine::kv_cache::tests::bench_kv_compression_and_flash_attention_matrix",
                ],
                "artifact_sha256": digests["xcframework"],
                "executed_log_sha256": log_digests["rust_mobile_core"],
            },
            "android_unit_tests": {
                "status": "passed",
                "executed_tests": 64,
                "failed_tests": 0,
                "ignored_tests": 0,
                "explicit_ignored_benchmarks": [],
                "artifact_sha256": digests["apk"],
                "executed_log_sha256": log_digests["android_unit_tests"],
            },
            "android_instrumentation": {
                "status": "passed",
                "executed_tests": 12,
                "failed_tests": 0,
                "ignored_tests": 0,
                "explicit_ignored_benchmarks": [],
                "artifact_sha256": digests["apk"],
                "tested_apk_sha256": digests["apk"],
                "tested_signing_cert_sha256": apk_cert_sha,
                "test_artifact_sha256": digests["android_test_apk"],
                "executed_log_sha256": log_digests["android_instrumentation"],
            },
            "ios_unit_tests": {
                "status": "passed",
                "executed_tests": 58,
                "failed_tests": 0,
                "ignored_tests": 0,
                "explicit_ignored_benchmarks": [],
                "artifact_sha256": digests["xcframework"],
                "executed_log_sha256": log_digests["ios_unit_tests"],
            },
            "ios_ui_tests": {
                "status": "passed",
                "executed_tests": 9,
                "failed_tests": 0,
                "ignored_tests": 0,
                "explicit_ignored_benchmarks": [],
                "artifact_sha256": digests["ipa"],
                "executed_log_sha256": log_digests["ios_ui_tests"],
            },
        },
    }


class TestVerifyMobileArtifactBoundEvidence(unittest.TestCase):
    def test_live_repository_contracts_pass_146_c99_110_jni_v0920(self) -> None:
        res = vma.check_all_repo_contracts(REPO_ROOT, require_package_swift_ios17=True)
        self.assertTrue(res["ok"], msg=f"Live repo contracts failed: {res}")

        abi = res["abi_and_readme_parity"]
        self.assertTrue(abi["headers_byte_identical"])
        self.assertEqual(abi["c99_header_symbol_count"], 150)
        self.assertEqual(abi["rust_ffi_symbol_count"], 150)
        self.assertEqual(abi["jni_export_count"], 115)

        ver = res["version_alignment"]
        self.assertEqual(ver["cargo_toml_version"], "0.9.25")
        self.assertEqual(ver["mobile_cargo_toml_version"], "0.9.25")
        self.assertTrue(ver["project_yml_marketing_versions"])
        self.assertEqual(set(ver["project_yml_marketing_versions"]), {"0.9.25"})
        self.assertEqual(ver["android_gradle_version_name"], "0.9.25")
        self.assertEqual(ver["android_gradle_version_code"], 925)

        ios = res["ios_deployment_targets"]
        self.assertEqual(ios["project_yml_options_ios"], ["17.0"])
        self.assertTrue(ios["project_yml_iphoneos_deployment_target"])
        self.assertEqual(set(ios["project_yml_iphoneos_deployment_target"]), {"17.0"})
        self.assertEqual(ios["package_swift_ios_major"], 17)
        self.assertTrue(ios["package_swift_ios_ge_17"])

    def test_live_mobile_ci_workflow_and_uitests_honest_biometric_contracts(self) -> None:
        ci_yml = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        for required_snippet in (
            "scripts/verify_mobile_artifact_bound_evidence.py",
            "--check-repo-contracts",
            "swift test",
            ":app:testDebugUnitTest",
            "adb shell am instrument",
            "adb shell pm path design.selfware.substrate",
            "adb pull",
            "reactivecircus/android-emulator-runner@a421e43855164a8197daf9d8d40fe71c6996bb0d",
            "--required-artifacts apk,android_test_apk,xcframework",
        ):
            self.assertIn(required_snippet, ci_yml)

        sha_pin_re = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*@[0-9a-f]{40}$")
        wf_uses = re.findall(r"^\s*(?:-\s*)?uses:\s*(\S+)", ci_yml, re.MULTILINE)
        self.assertGreaterEqual(len(wf_uses), 18)
        for action_ref in wf_uses:
            self.assertRegex(action_ref, sha_pin_re, msg=f"unpinned action in mobile-ci.yml: {action_ref}")

        uitest_swift = (
            REPO_ROOT
            / "mobile"
            / "ios"
            / "SelfwareSubstrateApp"
            / "UITests"
            / "SelfwareSubstrateUITests.swift"
        ).read_text(encoding="utf-8")
        self.assertIn('biometricsValue.label.contains("Simulated (matched)")', uitest_swift)
        self.assertIn('biometricsValue.label.contains("Face ID")', uitest_swift)
        self.assertIn("XCTAssertFalse", uitest_swift)

    def test_synthetic_repo_abi_header_rust_jni_and_readme_fail_closed_controls(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            _make_synthetic_repo(root, pkg_ios_ver=17)

            ok_res = vma.verify_abi_and_readme_parity(
                root,
                expected_c99_count=3,
                expected_jni_count=2,
            )
            self.assertTrue(ok_res["ok"], msg=str(ok_res))

            # 1. Byte drift in iOS C header fails closed even if symbols stay equal
            ios_hdr = (
                root
                / "mobile"
                / "ios"
                / "SelfwareSubstrate"
                / "Sources"
                / "CSelfwareMobile"
                / "include"
                / "c_selfware_mobile.h"
            )
            orig_hdr = ios_hdr.read_text(encoding="utf-8")
            ios_hdr.write_text(orig_hdr + "\n/* trailing drift */\n", encoding="utf-8")
            drift_res = vma.verify_abi_and_readme_parity(root, expected_c99_count=3, expected_jni_count=2)
            self.assertFalse(drift_res["ok"])
            self.assertFalse(drift_res["headers_byte_identical"])
            ios_hdr.write_text(orig_hdr, encoding="utf-8")

            # 2. Missing #[no_mangle] on Rust extern "C" fn fails closed
            ffi_rs = root / "crates" / "selfware-mobile" / "src" / "ffi.rs"
            orig_ffi = ffi_rs.read_text(encoding="utf-8")
            ffi_rs.write_text(orig_ffi.replace("#[no_mangle]\n", "", 1), encoding="utf-8")
            unmangled_res = vma.verify_abi_and_readme_parity(root, expected_c99_count=3, expected_jni_count=2)
            self.assertFalse(unmangled_res["ok"])
            self.assertTrue(any("missing_no_mangle" in e for e in unmangled_res["errors"]))
            ffi_rs.write_text(orig_ffi, encoding="utf-8")

            # 3. Stale README C99 or JNI count fails closed
            readme = root / "mobile" / "README.md"
            readme.write_text(
                "# Selfware Mobile Substrate v0.9.25 (iOS 17.0+)\n"
                "Binds to the 14-symbol C99 ABI and 13-symbol libselfware_mobile_jni.so.\n",
                encoding="utf-8",
            )
            stale_res = vma.verify_abi_and_readme_parity(root, expected_c99_count=3, expected_jni_count=2)
            self.assertFalse(stale_res["ok"])
            self.assertTrue(any("readme_c99_count_mismatch" in e for e in stale_res["errors"]))
            self.assertTrue(any("readme_jni_count_mismatch" in e for e in stale_res["errors"]))

    def test_ios_deployment_target_and_version_alignment_controls(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            _make_synthetic_repo(root, pkg_ios_ver=16)

            # Non-strict Package.swift mode passes project.yml >= 17.0 and reports v16 honestly
            honest_v16 = vma.verify_ios_deployment_targets(root, require_package_swift_ios17=False)
            self.assertTrue(honest_v16["ok"])
            self.assertEqual(honest_v16["package_swift_ios_major"], 16)
            self.assertFalse(honest_v16["package_swift_ios_ge_17"])
            self.assertEqual(honest_v16["package_swift_alignment_status"], "legacy_v16_reported_honestly")

            # Strict Package.swift mode fails closed on .iOS(.v16)
            strict_v16 = vma.verify_ios_deployment_targets(root, require_package_swift_ios17=True)
            self.assertFalse(strict_v16["ok"])

            # Bumping Package.swift to .iOS(.v17) passes strict mode
            _make_synthetic_repo(root, pkg_ios_ver=17)
            strict_v17 = vma.verify_ios_deployment_targets(root, require_package_swift_ios17=True)
            self.assertTrue(strict_v17["ok"])
            self.assertTrue(strict_v17["package_swift_ios_ge_17"])

            # Regressing project.yml target to 16.0 fails closed unconditionally
            proj_yml = root / "mobile" / "ios" / "SelfwareSubstrateApp" / "project.yml"
            proj_yml.write_text(
                proj_yml.read_text(encoding="utf-8").replace('deploymentTarget: "17.0"', 'deploymentTarget: "16.0"', 1),
                encoding="utf-8",
            )
            bad_proj = vma.verify_ios_deployment_targets(root, require_package_swift_ios17=False)
            self.assertFalse(bad_proj["ok"])

            # Regressing MARKETING_VERSION to 0.10.0 fails closed
            _make_synthetic_repo(root, pkg_ios_ver=17)
            proj_yml.write_text(
                proj_yml.read_text(encoding="utf-8").replace('MARKETING_VERSION: "0.9.25"', 'MARKETING_VERSION: "0.10.0"'),
                encoding="utf-8",
            )
            bad_ver = vma.verify_version_alignment(root)
            self.assertFalse(bad_ver["ok"])

            # Mismatched crates/selfware-mobile/Cargo.toml version fails closed
            _make_synthetic_repo(root, pkg_ios_ver=17)
            mob_cargo = root / "crates" / "selfware-mobile" / "Cargo.toml"
            mob_cargo.write_text(
                '[package]\nname = "selfware-mobile"\nversion = "0.10.0-alpha.1"\n',
                encoding="utf-8",
            )
            bad_mob_ver = vma.verify_version_alignment(root)
            self.assertFalse(bad_mob_ver["ok"])
            self.assertTrue(any("mobile_cargo_toml_version_mismatch" in e for e in bad_mob_ver["errors"]))

            # Mismatched versionCode (920 vs 925) or missing versionName in build.gradle.kts fails closed
            _make_synthetic_repo(root, pkg_ios_ver=17)
            gradle_kts = root / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build.gradle.kts"
            gradle_kts.write_text(
                'android {\n    defaultConfig {\n        versionCode = 920\n        versionName = "0.9.25"\n    }\n}\n',
                encoding="utf-8",
            )
            bad_code = vma.verify_version_alignment(root)
            self.assertFalse(bad_code["ok"])
            self.assertTrue(any("android_gradle_versionCode_mismatch" in e for e in bad_code["errors"]))

            gradle_kts.write_text(
                'android {\n    defaultConfig {\n        versionCode = 925\n    }\n}\n',
                encoding="utf-8",
            )
            missing_vname = vma.verify_version_alignment(root)
            self.assertFalse(missing_vname["ok"])
            self.assertTrue(any("android_gradle_missing_versionName" in e for e in missing_vname["errors"]))

            # Missing build.gradle.kts fails closed
            gradle_kts.unlink()
            missing_gradle = vma.verify_version_alignment(root)
            self.assertFalse(missing_gradle["ok"])
            self.assertTrue(any("missing_required_file" in e for e in missing_gradle["errors"]))

    def test_ms8_receipt_bound_to_artifacts_positive_and_fail_closed_matrix(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            logs = _make_suite_logs(base)
            digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}

            self.assertEqual(
                vma.extract_apk_signing_cert_sha256(arts["apk"]),
                hashlib.sha256(SYNTHETIC_APK_CERT_DER).hexdigest(),
            )

            valid_receipt = _make_valid_release_receipt(arts, logs)
            res_ok = vma.verify_receipt_bound_to_artifacts(
                valid_receipt,
                arts,
                expected_git_sha=VALID_TEST_GIT_SHA,
                suite_log_paths=logs,
            )
            self.assertTrue(res_ok["ok"], msg=str(res_ok))
            self.assertEqual(res_ok["decision"], vma.DECISION_CERTIFIED_RELEASE)

            # MS8f: Zero / placeholder / missing SHA-256 fails closed even if other hashes match
            for bad_digest in ("", "0", "0" * 64, "placeholder_sha256", "TBD", "deadbeef"):
                bad_rec = copy.deepcopy(valid_receipt)
                bad_rec["artifacts"]["apk"]["sha256"] = bad_digest
                r_zero = vma.verify_receipt_bound_to_artifacts(bad_rec, arts)
                self.assertFalse(r_zero["ok"])
                self.assertEqual(r_zero["decision"], vma.DECISION_BLOCKED_MISSING_DIGEST)

            # Missing .ipa from receipt fails closed in 4-artifact release mode
            missing_ipa_rec = copy.deepcopy(valid_receipt)
            del missing_ipa_rec["artifacts"]["ipa"]
            r_no_ipa = vma.verify_receipt_bound_to_artifacts(missing_ipa_rec, arts)
            self.assertFalse(r_no_ipa["ok"])
            self.assertEqual(r_no_ipa["decision"], vma.DECISION_BLOCKED_MISSING_DIGEST)

            # MS8b/c/d/e/h: Post-test repackaging of ANY single artifact (.apk, androidTest.apk, .ipa, .xcframework) invalidates sign-off
            for key_to_tamper in ("apk", "android_test_apk", "ipa"):
                target_file = arts[key_to_tamper]
                orig_bytes = target_file.read_bytes()
                target_file.write_bytes(orig_bytes + b"\x01")
                r_drift = vma.verify_receipt_bound_to_artifacts(valid_receipt, arts)
                self.assertFalse(r_drift["ok"], msg=f"Expected fail-closed on tampered {key_to_tamper}")
                self.assertEqual(r_drift["decision"], vma.DECISION_BLOCKED_HASH_MISMATCH)
                target_file.write_bytes(orig_bytes)

            # Mutate a nested binary inside SelfwareCore.xcframework bundle
            xcfw_lib = arts["xcframework"] / "ios-arm64" / "libselfware_mobile.a"
            orig_lib = xcfw_lib.read_bytes()
            xcfw_lib.write_bytes(orig_lib + b"\xff")
            r_xcfw_drift = vma.verify_receipt_bound_to_artifacts(valid_receipt, arts)
            self.assertFalse(r_xcfw_drift["ok"])
            self.assertEqual(r_xcfw_drift["decision"], vma.DECISION_BLOCKED_HASH_MISMATCH)
            xcfw_lib.write_bytes(orig_lib)

            # Symlink hijack on an artifact path fails closed
            sym_ipa = base / "symlink.ipa"
            os.symlink(arts["ipa"], sym_ipa)
            sym_arts = dict(arts)
            sym_arts["ipa"] = sym_ipa
            r_sym = vma.verify_receipt_bound_to_artifacts(valid_receipt, sym_arts)
            self.assertFalse(r_sym["ok"])
            self.assertEqual(r_sym["decision"], vma.DECISION_BLOCKED_MISSING_DIGEST)

            # MS8g: Matching hashes with failed / skipped / missing BrowserStack or simulator outcome fails closed
            for bad_outcome in ("failed", "skipped", "error", "unmeasured", "pending", ""):
                failed_rec = copy.deepcopy(valid_receipt)
                failed_rec["browserstack_outcome"] = bad_outcome
                r_fail = vma.verify_receipt_bound_to_artifacts(failed_rec, arts)
                self.assertFalse(r_fail["ok"])
                self.assertEqual(r_fail["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

            no_outcome_rec = {"artifacts": {k: {"sha256": sha} for k, sha in digests.items()}}
            r_empty_out = vma.verify_receipt_bound_to_artifacts(no_outcome_rec, arts)
            self.assertFalse(r_empty_out["ok"])
            self.assertEqual(r_empty_out["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

    def test_mc1_mc2_mc7_provenance_canonical_suites_git_sha_apk_and_ignored_tests(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            logs = _make_suite_logs(base)
            valid_receipt = _make_valid_release_receipt(arts, logs)
            other_sha = "a" * 64

            # 1. MC-1: Arbitrary / bogus non-empty suite names MUST NOT produce certification!
            bogus_only = copy.deepcopy(valid_receipt)
            bogus_only["suites"] = {
                "arbitrary_custom_smoke_suite": {
                    "status": "passed",
                    "executed_tests": 10,
                    "ignored_tests": 0,
                    "artifact_sha256": valid_receipt["artifacts"]["apk"]["sha256"],
                    "executed_log_sha256": other_sha,
                }
            }
            r_bogus_only = vma.verify_receipt_bound_to_artifacts(bogus_only, arts)
            self.assertFalse(r_bogus_only["ok"])
            self.assertEqual(r_bogus_only["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)
            self.assertTrue(any("non_canonical_suite_id" in e for e in r_bogus_only["errors"]))

            bogus_extra = copy.deepcopy(valid_receipt)
            bogus_extra["suites"]["bogus_injected_suite"] = copy.deepcopy(
                valid_receipt["suites"]["android_unit_tests"]
            )
            r_bogus_extra = vma.verify_receipt_bound_to_artifacts(bogus_extra, arts)
            self.assertFalse(r_bogus_extra["ok"])
            self.assertEqual(r_bogus_extra["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)
            self.assertTrue(any("non_canonical_suite_id:bogus_injected_suite" in e for e in r_bogus_extra["errors"]))

            # Missing any required canonical suite for target platform fails closed
            missing_instr = copy.deepcopy(valid_receipt)
            del missing_instr["suites"]["android_instrumentation"]
            r_no_instr = vma.verify_receipt_bound_to_artifacts(missing_instr, arts)
            self.assertFalse(r_no_instr["ok"])
            self.assertTrue(
                any("missing_required_canonical_suite:android_instrumentation" in e for e in r_no_instr["errors"])
            )

            # 2. MC-1: Placeholder, short, uppercase, zero, or missing git_sha fails closed
            for bad_git_sha in (
                None,
                "",
                "unknown",
                "${GITHUB_SHA:-unknown}",
                "HEAD",
                "1f803e144c12",
                "0" * 40,
                VALID_TEST_GIT_SHA.upper(),
                " " + VALID_TEST_GIT_SHA,
            ):
                bad_sha_rec = copy.deepcopy(valid_receipt)
                if bad_git_sha is None:
                    del bad_sha_rec["git_sha"]
                else:
                    bad_sha_rec["git_sha"] = bad_git_sha
                r_sha = vma.verify_receipt_bound_to_artifacts(bad_sha_rec, arts)
                self.assertFalse(r_sha["ok"], msg=f"Expected fail-closed for git_sha={bad_git_sha!r}")
                self.assertEqual(r_sha["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

            # Mismatched expected_git_sha fails closed
            r_wrong_commit = vma.verify_receipt_bound_to_artifacts(
                valid_receipt,
                arts,
                expected_git_sha="b" * 40,
            )
            self.assertFalse(r_wrong_commit["ok"])
            self.assertTrue(any("git_sha_mismatch" in e for e in r_wrong_commit["errors"]))

            # 3. MC-1: 0 executed tests or "OK (0 tests)" log fails closed
            zero_tests_rec = copy.deepcopy(valid_receipt)
            zero_tests_rec["suites"]["android_instrumentation"]["executed_tests"] = 0
            r_zero_tests = vma.verify_receipt_bound_to_artifacts(zero_tests_rec, arts)
            self.assertFalse(r_zero_tests["ok"])
            self.assertEqual(r_zero_tests["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

            ok_zero_log_rec = copy.deepcopy(valid_receipt)
            ok_zero_log_rec["suites"]["android_instrumentation"]["session_log"] = "Time: 0.01\nOK (0 tests)\n"
            r_ok_zero_log = vma.verify_receipt_bound_to_artifacts(ok_zero_log_rec, arts)
            self.assertFalse(r_ok_zero_log["ok"])
            self.assertTrue(any("zero_executed_tests" in e for e in r_ok_zero_log["errors"]))

            all_zero_cargo_log = (
                "running 0 tests\n"
                "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
                "   Doc-tests selfware_mobile\n"
                "running 0 tests\n"
                "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
            )
            self.assertTrue(vma._log_contains_zero_executed_tests(all_zero_cargo_log))

            # Missing or placeholder executed_log_sha256 or suite artifact_sha256 fails closed
            no_log_sha_rec = copy.deepcopy(valid_receipt)
            no_log_sha_rec["suites"]["ios_unit_tests"]["executed_log_sha256"] = "placeholder"
            r_no_log_sha = vma.verify_receipt_bound_to_artifacts(no_log_sha_rec, arts)
            self.assertFalse(r_no_log_sha["ok"])
            self.assertEqual(r_no_log_sha["decision"], vma.DECISION_BLOCKED_MISSING_DIGEST)

            # Tampering with on-disk log file after receipt emission fails closed on hash mismatch
            orig_instr_log = logs["android_instrumentation"].read_bytes()
            logs["android_instrumentation"].write_bytes(orig_instr_log + b"\nextra")
            r_log_tamper = vma.verify_receipt_bound_to_artifacts(valid_receipt, arts, suite_log_paths=logs)
            self.assertFalse(r_log_tamper["ok"])
            self.assertEqual(r_log_tamper["decision"], vma.DECISION_BLOCKED_HASH_MISMATCH)
            logs["android_instrumentation"].write_bytes(orig_instr_log)

            # 4. MC-2: Mismatched tested_apk_sha256 or signing_cert_sha256 fails closed
            drifted_tested_apk = copy.deepcopy(valid_receipt)
            drifted_tested_apk["suites"]["android_instrumentation"]["tested_apk_sha256"] = other_sha
            r_tested_drift = vma.verify_receipt_bound_to_artifacts(drifted_tested_apk, arts)
            self.assertFalse(r_tested_drift["ok"])
            self.assertEqual(r_tested_drift["decision"], vma.DECISION_BLOCKED_HASH_MISMATCH)
            self.assertTrue(any("tested_apk_sha256_mismatch" in e for e in r_tested_drift["errors"]))

            drifted_cert = copy.deepcopy(valid_receipt)
            drifted_cert["suites"]["android_instrumentation"]["tested_signing_cert_sha256"] = other_sha
            r_cert_drift = vma.verify_receipt_bound_to_artifacts(drifted_cert, arts)
            self.assertFalse(r_cert_drift["ok"])
            self.assertEqual(r_cert_drift["decision"], vma.DECISION_BLOCKED_HASH_MISMATCH)
            self.assertTrue(any("tested_signing_cert_sha256_mismatch" in e for e in r_cert_drift["errors"]))

            # 5. MC-7 & Audit Part-A #1: Unexpected ignored tests or hidden/filtered ignored counts fail closed
            unexp_ign_rec = copy.deepcopy(valid_receipt)
            unexp_ign_rec["suites"]["rust_mobile_core"]["ignored_tests"] = 3
            unexp_ign_rec["suites"]["rust_mobile_core"]["explicit_ignored_benchmarks"] = [
                "engine::k_quants::tests::bench_matvec_batch_q8_0_b8_vs_b1_speedup",
                "engine::kv_cache::tests::bench_kv_compression_and_flash_attention_matrix",
                "neural::tests::live_functiongemma_q8_0_metal_routes_a15_benchmark_turns_cleanly",
            ]
            r_unexp_ign = vma.verify_receipt_bound_to_artifacts(unexp_ign_rec, arts)
            self.assertFalse(r_unexp_ign["ok"])
            self.assertEqual(r_unexp_ign["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)
            self.assertTrue(any("unexpected_ignored_test" in e for e in r_unexp_ign["errors"]))

            unaccounted_ign = copy.deepcopy(valid_receipt)
            unaccounted_ign["suites"]["rust_mobile_core"]["ignored_tests"] = 3
            r_unacc = vma.verify_receipt_bound_to_artifacts(unaccounted_ign, arts)
            self.assertFalse(r_unacc["ok"])
            self.assertTrue(any("unaccounted_ignored_tests" in e for e in r_unacc["errors"]))

            cargo_with_third_ignored = (
                "test engine::k_quants::tests::bench_matvec_batch_q8_0_b8_vs_b1_speedup ... ignored\n"
                "test engine::kv_cache::tests::bench_kv_compression_and_flash_attention_matrix ... ignored\n"
                "test neural::tests::live_functiongemma_q8_0_metal_routes_a15_benchmark_turns_cleanly ... ignored\n"
                "test result: ok. 140 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out\n"
            )
            parsed_third = vma.parse_cargo_test_log_accounting(cargo_with_third_ignored)
            self.assertFalse(parsed_third["ok"])
            self.assertEqual(
                parsed_third["unexpected_ignored_tests"],
                ["neural::tests::live_functiongemma_q8_0_metal_routes_a15_benchmark_turns_cleanly"],
            )

            cargo_with_skip_filter = (
                "test result: ok. 140 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out\n"
            )
            parsed_filtered = vma.parse_cargo_test_log_accounting(cargo_with_skip_filter)
            self.assertFalse(parsed_filtered["ok"])
            self.assertTrue(any("filtered_out_forbidden" in e for e in parsed_filtered["errors"]))

    def test_cli_emit_and_verify_receipt_roundtrip_and_ci_subset_honesty(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            logs = _make_suite_logs(base)
            receipt_file = base / "ci_receipt.json"

            # Unsigned CI subset (apk + android_test_apk + xcframework, no ipa) reports honest subset decision
            rc_emit = vma.main(
                [
                    "--emit-receipt",
                    str(receipt_file),
                    "--git-sha",
                    VALID_TEST_GIT_SHA,
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                    "--outcome",
                    "android_unit_tests=passed",
                    "--suite-tests",
                    "android_unit_tests=64",
                    "--suite-log",
                    f"android_unit_tests={logs['android_unit_tests']}",
                    "--outcome",
                    "android_instrumentation=passed",
                    "--suite-tests",
                    "android_instrumentation=12",
                    "--suite-log",
                    f"android_instrumentation={logs['android_instrumentation']}",
                    "--outcome",
                    "ios_unit_tests=passed",
                    "--suite-tests",
                    "ios_unit_tests=58",
                    "--suite-log",
                    f"ios_unit_tests={logs['ios_unit_tests']}",
                ]
            )
            self.assertEqual(rc_emit, 0)

            # Full 4-artifact check MUST reject the 3-artifact CI receipt (no optimistic CertifiedArtifactBoundRelease!)
            rc_full = vma.main(
                [
                    "--verify-receipt",
                    str(receipt_file),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"ipa={arts['ipa']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                ]
            )
            self.assertEqual(rc_full, 1)

            # Explicit 3-artifact CI gate passes and marks full_four_artifact_release_certified=False
            rc_ci = vma.main(
                [
                    "--verify-receipt",
                    str(receipt_file),
                    "--expected-git-sha",
                    VALID_TEST_GIT_SHA,
                    "--required-artifacts",
                    "apk,android_test_apk,xcframework",
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                    "--suite-log",
                    f"android_unit_tests={logs['android_unit_tests']}",
                    "--suite-log",
                    f"android_instrumentation={logs['android_instrumentation']}",
                    "--suite-log",
                    f"ios_unit_tests={logs['ios_unit_tests']}",
                ]
            )
            self.assertEqual(rc_ci, 0)

            # Mutating androidTest.apk after receipt emission makes --verify-receipt fail closed
            arts["android_test_apk"].write_bytes(arts["android_test_apk"].read_bytes() + b"drift")
            rc_drifted = vma.main(
                [
                    "--verify-receipt",
                    str(receipt_file),
                    "--required-artifacts",
                    "apk,android_test_apk,xcframework",
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                ]
            )
            self.assertEqual(rc_drifted, 1)

    def test_mobile_ci_workflow_exact_emit_and_verify_argument_matrix(self) -> None:
        ci_yml = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")

        legacy_suite_ids = (
            "ios_swiftpm_tests",
            "ios_simulator_tests",
            "ios_swiftpm_and_simulator_tests",
            "android_jvm_unit_tests",
            "android_connected_emulator_tests",
            "repo_abi_and_version_contracts",
        )
        for legacy_id in legacy_suite_ids:
            self.assertNotIn(legacy_id, ci_yml, msg=f"Legacy non-canonical suite ID {legacy_id} in mobile-ci.yml")

        # Join shell line continuations so multi-line `verify_mobile_artifact_bound_evidence.py` invocations parse cleanly
        joined_lines: list[str] = []
        acc_line = ""
        for raw_ln in ci_yml.splitlines():
            stripped = raw_ln.strip()
            if not stripped or stripped.startswith("#"):
                if acc_line:
                    joined_lines.append(acc_line)
                    acc_line = ""
                continue
            if stripped.endswith("\\"):
                piece = stripped[:-1].strip()
                acc_line = f"{acc_line} {piece}".strip() if acc_line else piece
            else:
                full_cmd = f"{acc_line} {stripped}".strip() if acc_line else stripped
                acc_line = ""
                joined_lines.append(full_cmd)
        if acc_line:
            joined_lines.append(acc_line)

        vma_invocations: list[list[str]] = []
        for cmd_line in joined_lines:
            if "scripts/verify_mobile_artifact_bound_evidence.py" not in cmd_line:
                continue
            tokens = shlex.split(cmd_line)
            script_idx = next(
                (i for i, tok in enumerate(tokens) if tok.endswith("scripts/verify_mobile_artifact_bound_evidence.py")),
                -1,
            )
            if script_idx != -1:
                vma_invocations.append(tokens[script_idx + 1 :])

        emit_or_verify_cmds = [
            argv for argv in vma_invocations if "--emit-receipt" in argv or "--verify-receipt" in argv
        ]
        emit_cmds = [argv for argv in emit_or_verify_cmds if "--emit-receipt" in argv]
        verify_cmds = [argv for argv in emit_or_verify_cmds if "--verify-receipt" in argv]
        self.assertEqual(len(emit_cmds), 3, msg=f"Expected 3 --emit-receipt invocations, got {emit_cmds}")
        self.assertEqual(len(verify_cmds), 7, msg=f"Expected 7 --verify-receipt invocations, got {verify_cmds}")

        # Verify ANSI escape sequence stripping in `parse_cargo_test_log_accounting`
        ansi_cargo_log = (
            "running 3 tests\n"
            "test engine::k_quants::tests::bench_matvec_batch_q8_0_b8_vs_b1_speedup ... \x1b[33mignored\x1b[0m\n"
            "test engine::kv_cache::tests::bench_kv_compression_and_flash_attention_matrix ... \x1b[33mignored\x1b[0m\n"
            "test ffi::tests::init_and_destroy_smoke ... \x1b[32mok\x1b[0m\n"
            "test result: \x1b[32mok\x1b[0m. 1 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out\n"
        )
        ansi_acc = vma.parse_cargo_test_log_accounting(ansi_cargo_log)
        self.assertTrue(ansi_acc["ok"], msg=str(ansi_acc))
        self.assertEqual(ansi_acc["executed_tests"], 1)
        self.assertEqual(ansi_acc["ignored_tests"], 2)

        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            ws = pathlib.Path(td)
            (ws / "seed_arts").mkdir(parents=True, exist_ok=True)
            arts = _make_four_artifacts(ws / "seed_arts")
            logs = _make_suite_logs(ws / "seed_logs")

            # Stage Job 2 (`ios-xcframework`) workspace paths
            (ws / "build" / "logs").mkdir(parents=True, exist_ok=True)
            shutil.copytree(arts["xcframework"], ws / "build" / "SelfwareCore.xcframework")
            shutil.copy2(logs["ios_unit_tests"], ws / "build" / "logs" / "ios_unit_tests.log")
            shutil.copy2(logs["ios_ui_tests"], ws / "build" / "logs" / "ios_ui_tests.log")

            # Stage Job 3 (`android-arm64-aar`) workspace paths
            shutil.copy2(arts["apk"], ws / "selfware-substrate-arm64-debug.apk")
            shutil.copy2(arts["android_test_apk"], ws / "selfware-substrate-arm64-debug-androidTest.apk")
            shutil.copy2(logs["android_unit_tests"], ws / "android_unit_tests.log")

            # Stage Job 4 (`android-connected-emulator-evidence`) instrumentation log
            (ws / "build" / "evidence").mkdir(parents=True, exist_ok=True)
            shutil.copy2(logs["android_instrumentation"], ws / "build" / "evidence" / "android_emulator_instrument.log")
            (ws / "staged-rust").mkdir(parents=True, exist_ok=True)
            shutil.copy2(logs["rust_mobile_core"], ws / "staged-rust" / "rust_mobile_core.log")

            apk_sha = vma.compute_artifact_sha256(ws / "selfware-substrate-arm64-debug.apk")
            apk_cert_sha = vma.extract_apk_signing_cert_sha256(ws / "selfware-substrate-arm64-debug.apk")
            assert apk_cert_sha is not None

            env_map = {
                "${GITHUB_SHA}": VALID_TEST_GIT_SHA,
                "${IOS_UNIT_EXECUTED_TESTS}": "58",
                "${IOS_UI_EXECUTED_TESTS}": "9",
                "${ANDROID_UNIT_EXECUTED_TESTS}": "64",
                "${ANDROID_INSTR_EXECUTED_TESTS}": "12",
                "${TESTED_APK_SHA256}": apk_sha,
                "${TESTED_APK_CERT_SHA256}": apk_cert_sha,
            }

            def expand_and_rebase(raw_argv: list[str]) -> list[str]:
                out_argv: list[str] = ["--repo-root", str(REPO_ROOT)]
                i = 0
                while i < len(raw_argv):
                    tok = raw_argv[i]
                    for var_k, var_v in env_map.items():
                        tok = tok.replace(var_k, var_v)
                    if tok in ("--emit-receipt", "--verify-receipt") and i + 1 < len(raw_argv):
                        nxt = raw_argv[i + 1]
                        for var_k, var_v in env_map.items():
                            nxt = nxt.replace(var_k, var_v)
                        out_argv.extend([tok, str(ws / nxt)])
                        i += 2
                        continue
                    if tok in ("--artifact", "--suite-log") and i + 1 < len(raw_argv):
                        kv = raw_argv[i + 1]
                        for var_k, var_v in env_map.items():
                            kv = kv.replace(var_k, var_v)
                        k_part, v_part = kv.split("=", 1)
                        out_argv.extend([tok, f"{k_part}={ws / v_part}"])
                        i += 2
                        continue
                    out_argv.append(tok)
                    i += 1
                return out_argv

            prev_cwd = pathlib.Path.cwd()
            try:
                os.chdir(ws)
                for idx, raw_cmd in enumerate(emit_or_verify_cmds):
                    # Mirror GitHub Actions upload-artifact -> download-artifact staging before Job 4 runs
                    if any("staged-ios/" in t or "staged-android-apk/" in t for t in raw_cmd):
                        if not (ws / "staged-ios" / "build").exists():
                            (ws / "staged-ios" / "build" / "logs").mkdir(parents=True, exist_ok=True)
                            shutil.copytree(
                                ws / "build" / "SelfwareCore.xcframework",
                                ws / "staged-ios" / "build" / "SelfwareCore.xcframework",
                            )
                            shutil.copy2(
                                ws / "build" / "ios_xcframework_receipt.json",
                                ws / "staged-ios" / "build" / "ios_xcframework_receipt.json",
                            )
                            shutil.copy2(
                                ws / "build" / "logs" / "ios_unit_tests.log",
                                ws / "staged-ios" / "build" / "logs" / "ios_unit_tests.log",
                            )
                            shutil.copy2(
                                ws / "build" / "logs" / "ios_ui_tests.log",
                                ws / "staged-ios" / "build" / "logs" / "ios_ui_tests.log",
                            )
                        if not (ws / "staged-android-apk").exists():
                            (ws / "staged-android-apk").mkdir(parents=True, exist_ok=True)
                            shutil.copy2(
                                ws / "selfware-substrate-arm64-debug.apk",
                                ws / "staged-android-apk" / "selfware-substrate-arm64-debug.apk",
                            )
                            shutil.copy2(
                                ws / "selfware-substrate-arm64-debug-androidTest.apk",
                                ws / "staged-android-apk" / "selfware-substrate-arm64-debug-androidTest.apk",
                            )
                            shutil.copy2(
                                ws / "android_apk_build_receipt.json",
                                ws / "staged-android-apk" / "android_apk_build_receipt.json",
                            )
                            shutil.copy2(
                                ws / "android_unit_tests.log",
                                ws / "staged-android-apk" / "android_unit_tests.log",
                            )

                    expanded = expand_and_rebase(raw_cmd)
                    rc = vma.main(expanded)
                    self.assertEqual(rc, 0, msg=f"Workflow vma command #{idx} failed: {expanded}")

                final_rec_path = ws / "build" / "evidence" / "mobile_ci_artifact_bound_receipt.json"
                self.assertTrue(final_rec_path.is_file())
                final_rec = json.loads(final_rec_path.read_text(encoding="utf-8"))
                self.assertEqual(final_rec["schema_version"], vma.SCHEMA_VERSION)
                self.assertTrue(final_rec["verified"])
                self.assertEqual(final_rec["evidence_tier"], vma.EVIDENCE_TIER_HOST)
                self.assertFalse(final_rec["physical_device_certified"])
                self.assertEqual(final_rec["git_sha"], VALID_TEST_GIT_SHA)
                self.assertEqual(
                    set(final_rec["suites"].keys()),
                    {
                        "rust_mobile_core",
                        "ios_unit_tests",
                        "ios_ui_tests",
                        "android_unit_tests",
                        "android_instrumentation",
                    },
                )
                self.assertEqual(final_rec["suites"]["rust_mobile_core"]["executed_tests"], 140)
                self.assertEqual(final_rec["suites"]["rust_mobile_core"]["ignored_tests"], 2)
                self.assertEqual(final_rec["suites"]["android_instrumentation"]["tested_apk_sha256"], apk_sha)
                self.assertEqual(
                    final_rec["suites"]["android_instrumentation"]["tested_signing_cert_sha256"],
                    apk_cert_sha,
                )

                # Negative control 1: Drifted device-tested APK SHA-256 on the exact final emit+verify pair MUST fail closed!
                final_emit_raw = emit_cmds[-1]
                final_verify_raw = verify_cmds[-1]
                bad_env_emit = [
                    t.replace("${TESTED_APK_SHA256}", "f" * 64) for t in final_emit_raw
                ]
                rc_emit_bad_tested = vma.main(expand_and_rebase(bad_env_emit))
                self.assertEqual(rc_emit_bad_tested, 0)
                rc_verify_bad_tested = vma.main(expand_and_rebase(final_verify_raw))
                self.assertEqual(rc_verify_bad_tested, 1)

                # Negative control 2: --required-suites CANNOT weaken full 4-artifact release certification
                full_rec = _make_valid_release_receipt(arts, logs)
                del full_rec["suites"]["android_instrumentation"]
                res_full_weaken = vma.verify_receipt_bound_to_artifacts(
                    full_rec,
                    arts,
                    required_artifacts=vma.CANONICAL_FOUR_ARTIFACTS,
                    required_suites=("android_unit_tests",),
                )
                self.assertFalse(res_full_weaken["ok"])
                self.assertTrue(
                    any("full_release_cannot_omit_required_canonical_suite" in e for e in res_full_weaken["errors"])
                )
            finally:
                os.chdir(prev_cwd)

    def test_host_evidence_vs_physical_device_certification_six_positive_paths(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            logs = _make_suite_logs(base)
            host_receipt = _make_valid_release_receipt(arts, logs)

            # 1. Simulator / Emulator / Host-JNI receipts ALWAYS classify as host_evidence, never physical_device_certification
            res_host = vma.verify_receipt_bound_to_artifacts(
                host_receipt,
                arts,
                expected_git_sha=VALID_TEST_GIT_SHA,
                suite_log_paths=logs,
            )
            self.assertTrue(res_host["ok"])
            self.assertEqual(res_host["evidence_tier"], vma.EVIDENCE_TIER_HOST)
            self.assertFalse(res_host["physical_device_certified"])

            # 2. Requiring physical device certification rejects simulator/emulator/JVM host_evidence fail-closed
            res_req_phys = vma.verify_receipt_bound_to_artifacts(
                host_receipt,
                arts,
                expected_git_sha=VALID_TEST_GIT_SHA,
                suite_log_paths=logs,
                require_physical_device_certification=True,
            )
            self.assertFalse(res_req_phys["ok"])
            self.assertEqual(res_req_phys["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)
            self.assertEqual(res_req_phys["evidence_tier"], vma.EVIDENCE_TIER_HOST)
            self.assertFalse(res_req_phys["physical_device_certified"])
            self.assertIn(
                "physical_device_certification_required_got_host_evidence",
                res_req_phys["errors"],
            )

            # 3. Spoofing physical_device_certification without verified iOS + Android receipts fails closed
            spoof_rec = copy.deepcopy(host_receipt)
            spoof_rec["evidence_tier"] = vma.EVIDENCE_TIER_PHYSICAL_DEVICE
            spoof_rec["physical_device_certified"] = True
            res_spoof = vma.verify_receipt_bound_to_artifacts(spoof_rec, arts)
            self.assertFalse(res_spoof["ok"])
            self.assertEqual(res_spoof["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)
            self.assertIn("unverified_physical_device_certification_claim", res_spoof["errors"])

            ipa_sha = vma.compute_artifact_sha256(arts["ipa"])
            apk_sha = vma.compute_artifact_sha256(arts["apk"])

            def make_six_paths() -> Dict[str, Any]:
                return {
                    p_name: {"passed": True, "detail": f"verified {p_name} on physical hardware"}
                    for p_name in vma.CANONICAL_SIX_POSITIVE_PATHS
                }

            ios_phys = {
                "evidence_tier": vma.EVIDENCE_TIER_PHYSICAL_DEVICE,
                "platform": "ios",
                "git_sha": VALID_TEST_GIT_SHA,
                "device_model": "iPhone 16 Pro",
                "os_version": "iOS 18.6",
                "hardware_identifier": "iPhone17,1",
                "is_simulator": False,
                "secure_enclave_available": True,
                "artifact_sha256": ipa_sha,
                "session_provenance": {
                    "provider": "browserstack_app_automate_xcuitest",
                    "build_id": "bs_ios_build_01",
                    "session_id": "bs_ios_sess_01",
                },
                "positive_paths": make_six_paths(),
            }
            android_phys = {
                "evidence_tier": vma.EVIDENCE_TIER_PHYSICAL_DEVICE,
                "platform": "android",
                "git_sha": VALID_TEST_GIT_SHA,
                "device_model": "Google Pixel 9 Pro",
                "os_version": "Android 15 (API 35)",
                "hardware_identifier": "caiman",
                "is_emulator": False,
                "hardware_keystore_backed": True,
                "artifact_sha256": apk_sha,
                "session_provenance": {
                    "provider": "browserstack_app_automate_espresso",
                    "build_id": "bs_and_build_01",
                    "session_id": "bs_and_sess_01",
                },
                "positive_paths": make_six_paths(),
            }

            # 4. Simulator or emulator masquerading as physical device fails closed
            sim_ios = copy.deepcopy(ios_phys)
            sim_ios["is_simulator"] = True
            self.assertFalse(
                vma.verify_physical_device_positive_paths_receipt(sim_ios, expected_platform="ios")["ok"]
            )
            emu_android = copy.deepcopy(android_phys)
            emu_android["hardware_identifier"] = "sdk_gphone64_arm64"
            self.assertFalse(
                vma.verify_physical_device_positive_paths_receipt(emu_android, expected_platform="android")["ok"]
            )

            # 5. Failing or omitting ANY of the 6 positive paths fails closed
            for missing_key in vma.CANONICAL_SIX_POSITIVE_PATHS:
                broken_ios = copy.deepcopy(ios_phys)
                broken_ios["positive_paths"][missing_key]["passed"] = False
                res_broken = vma.verify_dual_platform_physical_device_certification(broken_ios, android_phys)
                self.assertFalse(res_broken["ok"])
                self.assertFalse(res_broken["physical_device_certified"])
                self.assertEqual(res_broken["evidence_tier"], vma.EVIDENCE_TIER_HOST)

            # 6. Dual-platform physical iOS + Android 6-path receipts certify cleanly via CLI emit + verify
            ios_phys_path = base / "physical_ios_pos6.json"
            and_phys_path = base / "physical_android_pos6.json"
            ios_phys_path.write_text(json.dumps(ios_phys, indent=2), encoding="utf-8")
            and_phys_path.write_text(json.dumps(android_phys, indent=2), encoding="utf-8")
            cert_rec_path = base / "physical_certified_receipt.json"

            emitted_phys = vma.emit_artifact_bound_receipt(
                cert_rec_path,
                arts,
                {
                    "rust_mobile_core": "passed",
                    "android_unit_tests": "passed",
                    "android_instrumentation": "passed",
                    "ios_unit_tests": "passed",
                    "ios_ui_tests": "passed",
                },
                git_sha=VALID_TEST_GIT_SHA,
                suite_executed_tests={
                    "rust_mobile_core": 140,
                    "android_unit_tests": 64,
                    "android_instrumentation": 12,
                    "ios_unit_tests": 58,
                    "ios_ui_tests": 9,
                },
                suite_ignored_tests={"rust_mobile_core": 2},
                suite_explicit_ignored_benchmarks={
                    "rust_mobile_core": [
                        "engine::k_quants::tests::bench_matvec_batch_q8_0_b8_vs_b1_speedup",
                        "engine::kv_cache::tests::bench_kv_compression_and_flash_attention_matrix",
                    ]
                },
                suite_log_paths=logs,
                physical_ios_receipt_path=ios_phys_path,
                physical_android_receipt_path=and_phys_path,
            )
            self.assertEqual(emitted_phys["evidence_tier"], vma.EVIDENCE_TIER_PHYSICAL_DEVICE)
            self.assertTrue(emitted_phys["physical_device_certified"])

            verified_phys = vma.verify_receipt_bound_to_artifacts(
                emitted_phys,
                arts,
                expected_git_sha=VALID_TEST_GIT_SHA,
                suite_log_paths=logs,
                require_physical_device_certification=True,
            )
            self.assertTrue(verified_phys["ok"], msg=str(verified_phys))
            self.assertEqual(verified_phys["evidence_tier"], vma.EVIDENCE_TIER_PHYSICAL_DEVICE)
            self.assertTrue(verified_phys["physical_device_certified"])

    def test_zero_fstring_backslashes_and_stdlib_only_imports(self) -> None:
        stdlib_allowed = {
            "__future__",
            "argparse",
            "ast",
            "contextlib",
            "copy",
            "datetime",
            "hashlib",
            "io",
            "json",
            "os",
            "pathlib",
            "re",
            "shlex",
            "shutil",
            "struct",
            "subprocess",
            "sys",
            "tempfile",
            "typing",
            "unittest",
            "verify_mobile_artifact_bound_evidence",
            "zipfile",
        }
        for py_path in (
            SCRIPTS_DIR / "verify_mobile_artifact_bound_evidence.py",
             pathlib.Path(__file__).resolve(),
        ):
            src = py_path.read_text(encoding="utf-8")
            tree = ast.parse(src, filename=str(py_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".")[0]
                        self.assertIn(top, stdlib_allowed, msg=f"Non-stdlib import {top} in {py_path}")
                elif isinstance(node, ast.ImportFrom) and node.module:
                    top = node.module.split(".")[0]
                    self.assertIn(top, stdlib_allowed, msg=f"Non-stdlib import {top} in {py_path}")
                elif isinstance(node, ast.JoinedStr):
                    segment = ast.get_source_segment(src, node) or ""
                    for expr in node.values:
                        if isinstance(expr, ast.FormattedValue):
                            expr_seg = ast.get_source_segment(src, expr) or ""
                            self.assertNotIn(
                                "\\",
                                expr_seg,
                                msg=f"f-string expression backslash in {py_path}: {segment}",
                            )


if __name__ == "__main__":
    unittest.main()
