#!/usr/bin/env python3
"""Stdlib-only unit tests for `scripts/verify_mobile_artifact_bound_evidence.py` (`P1 #9` / `MS8`).

100% Python 3.9+ standard library only (`python3 -m venv --without-pip` safe, zero f-string backslashes).
"""

from __future__ import annotations

import ast
import contextlib
import io
import json
import os
import pathlib
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from typing import Dict

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_mobile_artifact_bound_evidence as vma  # noqa: E402


def _make_synthetic_repo(root: pathlib.Path, *, pkg_ios_ver: int = 17) -> None:
    """Populate a minimal synthetic repository tree matching all `v0.9.20` contracts."""
    (root / "Cargo.toml").write_text(
        '[package]\nname = "selfware"\nversion = "0.9.20"\nedition = "2021"\n',
        encoding="utf-8",
    )
    mobile_cargo = root / "crates" / "selfware-mobile" / "Cargo.toml"
    mobile_cargo.parent.mkdir(parents=True, exist_ok=True)
    mobile_cargo.write_text(
        '[package]\nname = "selfware-mobile"\nversion = "0.9.20"\nedition = "2021"\n',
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
        'android {\n'
        '    defaultConfig {\n'
        '        minSdk = 29\n'
        '        targetSdk = 35\n'
        '        versionCode = 920\n'
        '        versionName = "0.9.20"\n'
        '    }\n'
        '}\n',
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
        '    MARKETING_VERSION: "0.9.20"\n'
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
        "# Selfware Mobile Substrate v0.9.20 (iOS 17.0+ & Android 10+)\n\n"
        "Binds to the `3`-symbol C99 ABI and `2` `JNIEXPORT` bridge functions.\n",
        encoding="utf-8",
    )


def _make_four_artifacts(base_dir: pathlib.Path) -> Dict[str, pathlib.Path]:
    apk = base_dir / "selfware-substrate-arm64-debug.apk"
    test_apk = base_dir / "selfware-substrate-arm64-debug-androidTest.apk"
    ipa = base_dir / "SelfwareSubstrate.ipa"
    xcfw = base_dir / "SelfwareCore.xcframework"

    apk.write_bytes(b"PK\x03\x04-valid-arm64-debug-apk-payload-v0.9.20")
    test_apk.write_bytes(b"PK\x03\x04-valid-arm64-androidTest-apk-payload-v0.9.20")
    ipa.write_bytes(b"PK\x03\x04-valid-signed-ios-ipa-payload-v0.9.20")

    (xcfw / "ios-arm64" / "Headers").mkdir(parents=True, exist_ok=True)
    (xcfw / "Info.plist").write_text("<plist version=\"1.0\"></plist>\n", encoding="utf-8")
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


class TestVerifyMobileArtifactBoundEvidence(unittest.TestCase):
    def test_live_repository_contracts_pass_146_c99_146_jni_v0920(self) -> None:
        res = vma.check_all_repo_contracts(REPO_ROOT, require_package_swift_ios17=True)
        self.assertTrue(res["ok"], msg=f"Live repo contracts failed: {res}")

        abi = res["abi_and_readme_parity"]
        self.assertTrue(abi["headers_byte_identical"])
        self.assertEqual(abi["c99_header_symbol_count"], 146)
        self.assertEqual(abi["rust_ffi_symbol_count"], 146)
        self.assertEqual(abi["jni_export_count"], 146)

        ver = res["version_alignment"]
        self.assertEqual(ver["cargo_toml_version"], "0.9.20")
        self.assertEqual(ver["selfware_mobile_cargo_toml_version"], "0.9.20")
        self.assertTrue(ver["project_yml_marketing_versions"])
        self.assertEqual(set(ver["project_yml_marketing_versions"]), {"0.9.20"})
        self.assertEqual(ver["android_gradle_version_name"], "0.9.20")
        self.assertEqual(ver["android_gradle_version_code"], 920)
        self.assertEqual(ver["android_gradle_min_sdk"], 29)
        self.assertEqual(ver["android_gradle_target_sdk"], 35)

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
            "adb shell am instrument -w -r -e debug false",
            "on_device_pre_test_sha256.json",
            "on_device_post_test_sha256.json",
            "--parse-am-instrument-log build/evidence/android_emulator_instrument.log",
            "build/evidence/connected-junit/TEST-installed-artifact-androidTest.xml",
            "--derive-outcomes-from-json",
            "--derive-outcomes-from-junit",
            "reactivecircus/android-emulator-runner@v2",
            "--required-artifacts apk,android_test_apk,xcframework",
        ):
            self.assertIn(required_snippet, ci_yml)
        # Connected emulator job must NEVER rebuild/reinstall over staged APKs or hardcode --outcome ...=passed literals.
        self.assertNotIn(":app:connectedDebugAndroidTest", ci_yml)
        self.assertNotIn("--outcome ", ci_yml)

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
                "# Selfware Mobile Substrate v0.9.20 (iOS 17.0+)\n"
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
                proj_yml.read_text(encoding="utf-8").replace('MARKETING_VERSION: "0.9.20"', 'MARKETING_VERSION: "0.10.0"'),
                encoding="utf-8",
            )
            bad_ver = vma.verify_version_alignment(root)
            self.assertFalse(bad_ver["ok"])

            # Crate version drift in crates/selfware-mobile/Cargo.toml ("0.10.0-alpha.1") fails closed
            _make_synthetic_repo(root, pkg_ios_ver=17)
            mobile_cargo = root / "crates" / "selfware-mobile" / "Cargo.toml"
            mobile_cargo.write_text(
                '[package]\nname = "selfware-mobile"\nversion = "0.10.0-alpha.1"\nedition = "2021"\n',
                encoding="utf-8",
            )
            bad_crate_ver = vma.verify_version_alignment(root)
            self.assertFalse(bad_crate_ver["ok"])
            self.assertTrue(
                any("selfware_mobile_cargo_toml_version_mismatch" in e for e in bad_crate_ver["errors"]),
                msg=str(bad_crate_ver),
            )

            # Android versionCode, minSdk, or targetSdk drift in app/build.gradle.kts fails closed
            gradle_kts = root / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build.gradle.kts"
            for old_s, new_s, expected_err in (
                ("versionCode = 920", "versionCode = 915", "android_gradle_versionCode_mismatch"),
                ("minSdk = 29", "minSdk = 31", "android_gradle_minSdk_mismatch"),
                ("targetSdk = 35", "targetSdk = 34", "android_gradle_targetSdk_mismatch"),
            ):
                _make_synthetic_repo(root, pkg_ios_ver=17)
                gradle_kts.write_text(
                    gradle_kts.read_text(encoding="utf-8").replace(old_s, new_s),
                    encoding="utf-8",
                )
                bad_gradle = vma.verify_version_alignment(root)
                self.assertFalse(bad_gradle["ok"], msg=f"Expected fail-closed for {new_s}")
                self.assertTrue(
                    any(expected_err in e for e in bad_gradle["errors"]),
                    msg=str(bad_gradle),
                )

    def test_ms8_receipt_bound_to_artifacts_positive_and_fail_closed_matrix(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}

            valid_receipt = {
                "artifacts": {k: {"sha256": sha} for k, sha in digests.items()},
                "browserstack_outcome": "passed",
                "simulator_outcome": "passed",
                "android_tests_passed": True,
                "ios_tests_passed": True,
                "ci_parity_suite_passed": True,
            }
            res_ok = vma.verify_receipt_bound_to_artifacts(valid_receipt, arts)
            self.assertTrue(res_ok["ok"], msg=str(res_ok))
            self.assertEqual(res_ok["decision"], vma.DECISION_CERTIFIED_RELEASE)

            # MS8f: Zero / placeholder / missing SHA-256 fails closed even if other hashes match
            for bad_digest in ("", "0", "0" * 64, "placeholder_sha256", "TBD", "deadbeef"):
                bad_rec = {
                    "artifacts": {
                        "apk": bad_digest,
                        "android_test_apk": digests["android_test_apk"],
                        "ipa": digests["ipa"],
                        "xcframework": digests["xcframework"],
                    },
                    "outcome": "passed",
                }
                r_zero = vma.verify_receipt_bound_to_artifacts(bad_rec, arts)
                self.assertFalse(r_zero["ok"])
                self.assertEqual(r_zero["decision"], vma.DECISION_BLOCKED_MISSING_DIGEST)

            # Missing .ipa from receipt fails closed in 4-artifact release mode
            missing_ipa_rec = {
                "artifacts": {k: sha for k, sha in digests.items() if k != "ipa"},
                "outcome": "passed",
            }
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
                failed_rec = dict(valid_receipt)
                failed_rec["browserstack_outcome"] = bad_outcome
                r_fail = vma.verify_receipt_bound_to_artifacts(failed_rec, arts)
                self.assertFalse(r_fail["ok"])
                self.assertEqual(r_fail["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

            no_outcome_rec = {"artifacts": {k: {"sha256": sha} for k, sha in digests.items()}}
            r_empty_out = vma.verify_receipt_bound_to_artifacts(no_outcome_rec, arts)
            self.assertFalse(r_empty_out["ok"])
            self.assertEqual(r_empty_out["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

    def test_cli_emit_and_verify_receipt_roundtrip_and_ci_subset_honesty(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            receipt_file = base / "ci_receipt.json"

            #Unsigned CI subset (apk + android_test_apk + xcframework, no ipa) reports honest subset decision
            rc_emit = vma.main(
                [
                    "--emit-receipt",
                    str(receipt_file),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                    "--outcome",
                    "android_emulator=passed",
                    "--outcome",
                    "ios_simulator=passed",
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

    def test_derive_outcomes_from_json_and_junit_pass_and_fail_closed_matrix(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)

            # 1. Passing JSON + passing JUnit directory emits a verified passing receipt
            json_ok = base / "ios_evidence_ok.json"
            json_ok.write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 14,
                        "passed_tests": 14,
                        "failures": 0,
                        "errors": 0,
                        "skipped_tests": 0,
                        "xctest_counts": {
                            "SelfwareSubstrateTests.xctest": 9,
                            "SelfwareSubstrateUITests.xctest": 5,
                        },
                    }
                ),
                encoding="utf-8",
            )
            report_ok = base / "mobile_validation_report_ok.json"
            report_ok.write_text(
                json.dumps(
                    {
                        "overall_status": "PASS",
                        "verified": True,
                        "missing_artifact_hashes": [],
                        "summary": {"total": 2, "passed": 2, "failed": 0, "skipped": 0},
                        "stages": [
                            {"id": "ios.s1", "status": "PASS"},
                            {"id": "ios.s2", "status": "PASS"},
                        ],
                    }
                ),
                encoding="utf-8",
            )
            junit_dir_ok = base / "junit_ok"
            junit_dir_ok.mkdir()
            (junit_dir_ok / "TEST-unit.xml").write_text(
                '<testsuite name="design.selfware.substrate.UnitTest" tests="7" failures="0" errors="0" skipped="0">'
                '<testcase classname="design.selfware.substrate.UnitTest" name="t1" time="0.01"/>'
                "</testsuite>\n",
                encoding="utf-8",
            )

            rec_ok = base / "derived_ok_receipt.json"
            rc_ok = vma.main(
                [
                    "--emit-receipt",
                    str(rec_ok),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                    "--derive-outcomes-from-json",
                    f"ios_tests={json_ok}",
                    "--derive-outcomes-from-json",
                    f"sim_report={report_ok}",
                    "--derive-outcomes-from-junit",
                    f"android_unit={junit_dir_ok}",
                ]
            )
            self.assertEqual(rc_ok, 0)
            rec_ok_obj = json.loads(rec_ok.read_text(encoding="utf-8"))
            self.assertEqual(rec_ok_obj["status"], "passed")
            self.assertTrue(rec_ok_obj["verified"])
            self.assertEqual(
                rec_ok_obj["outcomes"],
                {"ios_tests": "passed", "sim_report": "passed", "android_unit": "passed"},
            )
            rc_ver_ok = vma.main(
                [
                    "--verify-receipt",
                    str(rec_ok),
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
            self.assertEqual(rc_ver_ok, 0)

            # 2. JSON fail-closed cases: 0 tests, 1 failure, 1 error, skipped tests, skipped validation stage, missing positive proof
            bad_json_payloads = [
                ("zero_executed", {"status": "passed", "verified": True, "executed_tests": 0, "failures": 0, "errors": 0}),
                ("zero_xctest_bundle", {"status": "passed", "verified": True, "xctest_counts": {"SelfwareSubstrateTests.xctest": 0}}),
                ("one_failure", {"status": "passed", "verified": True, "executed_tests": 5, "failures": 1, "errors": 0}),
                ("one_error", {"status": "passed", "verified": True, "executed_tests": 5, "failures": 0, "errors": 1}),
                ("one_skipped", {"status": "passed", "verified": True, "executed_tests": 5, "failures": 0, "errors": 0, "skipped_tests": 1}),
                ("no_counts", {"status": "passed", "verified": True}),
                (
                    "skipped_stage_report",
                    {
                        "overall_status": "INCOMPLETE_SKIP",
                        "verified": False,
                        "summary": {"total": 2, "passed": 1, "failed": 0, "skipped": 1},
                        "stages": [
                            {"id": "android.s1", "status": "PASS"},
                            {"id": "android.s2", "status": "SKIP"},
                        ],
                    },
                ),
            ]
            for label, payload in bad_json_payloads:
                bad_j = base / f"bad_{label}.json"
                bad_j.write_text(json.dumps(payload), encoding="utf-8")
                bad_rec = base / f"rec_bad_json_{label}.json"
                rc_bad = vma.main(
                    [
                        "--emit-receipt",
                        str(bad_rec),
                        "--artifact",
                        f"apk={arts['apk']}",
                        "--derive-outcomes-from-json",
                        f"suite={bad_j}",
                    ]
                )
                self.assertEqual(rc_bad, 1, msg=f"Expected fail-closed exit 1 for JSON {label}")
                emitted_bad = json.loads(bad_rec.read_text(encoding="utf-8"))
                self.assertNotEqual(emitted_bad["status"], "passed", msg=f"Must never emit passed for {label}")
                self.assertFalse(emitted_bad["verified"], msg=f"Must never set verified=True for {label}")

            # 3. JUnit fail-closed cases: 0 tests, 1 failure, 1 error, 1 skipped, empty dir, malformed XML
            bad_junit_xmls = [
                ("zero_tests", '<testsuite name="S" tests="0" failures="0" errors="0" skipped="0"/>'),
                ("one_failure", '<testsuite name="S" tests="3" failures="1" errors="0" skipped="0"/>'),
                ("child_failure_unreported_in_attr", '<testsuite name="S" tests="1" failures="0" errors="0" skipped="0"><testcase classname="C" name="t"><failure message="boom"/></testcase></testsuite>'),
                ("one_error", '<testsuite name="S" tests="3" failures="0" errors="1" skipped="0"/>'),
                ("one_skipped", '<testsuite name="S" tests="3" failures="0" errors="0" skipped="1"/>'),
                ("malformed_xml", "<testsuite><unclosed>"),
            ]
            for label, xml_body in bad_junit_xmls:
                xf = base / f"bad_{label}.xml"
                xf.write_text(xml_body, encoding="utf-8")
                bad_rec = base / f"rec_bad_junit_{label}.json"
                rc_bad_x = vma.main(
                    [
                        "--emit-receipt",
                        str(bad_rec),
                        "--artifact",
                        f"apk={arts['apk']}",
                        "--derive-outcomes-from-junit",
                        f"junit_suite={xf}",
                    ]
                )
                self.assertEqual(rc_bad_x, 1, msg=f"Expected fail-closed exit 1 for JUnit {label}")
                emitted_bad_x = json.loads(bad_rec.read_text(encoding="utf-8"))
                self.assertNotEqual(emitted_bad_x["status"], "passed", msg=f"Must never emit passed for JUnit {label}")
                self.assertFalse(emitted_bad_x["verified"])

            empty_junit_dir = base / "empty_junit"
            empty_junit_dir.mkdir()
            rc_empty_dir = vma.main(
                [
                    "--emit-receipt",
                    str(base / "rec_empty_junit.json"),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--derive-outcomes-from-junit",
                    f"junit_suite={empty_junit_dir}",
                ]
            )
            self.assertEqual(rc_empty_dir, 1)

    def test_parse_am_instrument_raw_log_junit_and_device_sha256_binding(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            apk_sha = vma.compute_artifact_sha256(arts["apk"])
            test_apk_sha = vma.compute_artifact_sha256(arts["android_test_apk"])

            manifest_path = base / "android_apk_sha256_manifest.json"
            manifest_path.write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "artifacts": {
                            "apk": {"sha256": apk_sha},
                            "android_test_apk": {"sha256": test_apk_sha},
                        },
                    }
                ),
                encoding="utf-8",
            )
            pre_sha = base / "pre.json"
            post_sha = base / "post.json"
            for p_sha in (pre_sha, post_sha):
                p_sha.write_text(
                    json.dumps(
                        {
                            "installed_device_apk_sha256": apk_sha,
                            "installed_device_test_apk_sha256": test_apk_sha,
                        }
                    ),
                    encoding="utf-8",
                )

            raw_pass_log = base / "instrument_pass.log"
            raw_pass_log.write_text(
                "INSTRUMENTATION_STATUS: class=design.selfware.substrate.NativeSubstrateLaunchInstrumentedTest\r\n"
                "INSTRUMENTATION_STATUS: current=1\r\n"
                "INSTRUMENTATION_STATUS: numtests=2\r\n"
                "INSTRUMENTATION_STATUS: test=nativeLibrariesDlopenCleanlyWithoutUnsatisfiedLinkError\r\n"
                "INSTRUMENTATION_STATUS_CODE: 1\r\n"
                "INSTRUMENTATION_STATUS: class=design.selfware.substrate.NativeSubstrateLaunchInstrumentedTest\r\n"
                "INSTRUMENTATION_STATUS: current=1\r\n"
                "INSTRUMENTATION_STATUS: numtests=2\r\n"
                "INSTRUMENTATION_STATUS: test=nativeLibrariesDlopenCleanlyWithoutUnsatisfiedLinkError\r\n"
                "INSTRUMENTATION_STATUS_CODE: 0\r\n"
                "INSTRUMENTATION_STATUS: class=design.selfware.substrate.SelfwareSubstrateInstrumentedTest\r\n"
                "INSTRUMENTATION_STATUS: current=2\r\n"
                "INSTRUMENTATION_STATUS: numtests=2\r\n"
                "INSTRUMENTATION_STATUS: test=rustJniEndToEndVoiceMorphActionRollbackAndZeroEgress\r\n"
                "INSTRUMENTATION_STATUS_CODE: 1\r\n"
                "INSTRUMENTATION_STATUS: class=design.selfware.substrate.SelfwareSubstrateInstrumentedTest\r\n"
                "INSTRUMENTATION_STATUS: current=2\r\n"
                "INSTRUMENTATION_STATUS: numtests=2\r\n"
                "INSTRUMENTATION_STATUS: test=rustJniEndToEndVoiceMorphActionRollbackAndZeroEgress\r\n"
                "INSTRUMENTATION_STATUS_CODE: 0\r\n"
                "INSTRUMENTATION_RESULT: stream=\r\n"
                "Time: 1.85\r\n\r\n"
                "OK (2 tests)\r\n\r\n"
                "INSTRUMENTATION_CODE: -1\r\n",
                encoding="utf-8",
            )

            junit_out = base / "connected-junit" / "TEST-installed-artifact-androidTest.xml"
            ev_out = base / "android_connected_test_evidence.json"
            rc_inst_ok = vma.main(
                [
                    "--parse-am-instrument-log",
                    str(raw_pass_log),
                    "--write-instrument-junit-xml",
                    str(junit_out),
                    "--write-connected-evidence-json",
                    str(ev_out),
                    "--upstream-apk-manifest",
                    str(manifest_path),
                    "--pre-test-device-sha256",
                    str(pre_sha),
                    "--post-test-device-sha256",
                    str(post_sha),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                ]
            )
            self.assertEqual(rc_inst_ok, 0)
            ev_obj = json.loads(ev_out.read_text(encoding="utf-8"))
            self.assertEqual(ev_obj["status"], "passed")
            self.assertTrue(ev_obj["verified"])
            self.assertEqual(ev_obj["executed_tests"], 2)
            self.assertEqual(ev_obj["installed_device_apk_sha256"], apk_sha)
            self.assertEqual(ev_obj["installed_device_test_apk_sha256"], test_apk_sha)
            xml_root = ET.parse(junit_out).getroot()
            self.assertEqual(xml_root.attrib["tests"], "2")
            self.assertEqual(xml_root.attrib["failures"], "0")
            self.assertEqual(xml_root.attrib["errors"], "0")

            # Both generated files derive "passed" cleanly
            self.assertEqual(vma.derive_outcome_from_json_path(ev_out)["status"], "passed")
            self.assertEqual(vma.derive_outcome_from_junit_path(junit_out.parent)["status"], "passed")

            # Post-test on-device SHA-256 drift (e.g. mid-run rebuild/reinstall swap) fails closed!
            drifted_post = base / "post_drifted.json"
            drifted_post.write_text(
                json.dumps(
                    {
                        "installed_device_apk_sha256": "f" * 64,
                        "installed_device_test_apk_sha256": test_apk_sha,
                    }
                ),
                encoding="utf-8",
            )
            ev_drift = base / "evidence_drift.json"
            rc_drift = vma.main(
                [
                    "--parse-am-instrument-log",
                    str(raw_pass_log),
                    "--write-connected-evidence-json",
                    str(ev_drift),
                    "--upstream-apk-manifest",
                    str(manifest_path),
                    "--pre-test-device-sha256",
                    str(pre_sha),
                    "--post-test-device-sha256",
                    str(drifted_post),
                ]
            )
            self.assertEqual(rc_drift, 1)
            self.assertFalse(json.loads(ev_drift.read_text(encoding="utf-8"))["verified"])

            # Failure (-2), Error (-1), Ignored (-3), Crash (unfinished code 1), and 0-test streams all fail closed
            for bad_stream in (
                "INSTRUMENTATION_STATUS: class=C\nINSTRUMENTATION_STATUS: test=t1\nINSTRUMENTATION_STATUS_CODE: 1\n"
                "INSTRUMENTATION_STATUS: class=C\nINSTRUMENTATION_STATUS: test=t1\nINSTRUMENTATION_STATUS: stack=AssertionError\nINSTRUMENTATION_STATUS_CODE: -2\n"
                "INSTRUMENTATION_RESULT: stream=\nFAILURES!!!\nTests run: 1,  Failures: 1\nINSTRUMENTATION_CODE: -1\n",
                "INSTRUMENTATION_STATUS: class=C\nINSTRUMENTATION_STATUS: test=t1\nINSTRUMENTATION_STATUS_CODE: 1\n"
                "INSTRUMENTATION_STATUS: class=C\nINSTRUMENTATION_STATUS: test=t1\nINSTRUMENTATION_STATUS_CODE: -1\n"
                "INSTRUMENTATION_RESULT: stream=\nFAILURES!!!\nINSTRUMENTATION_CODE: -1\n",
                "INSTRUMENTATION_STATUS: class=C\nINSTRUMENTATION_STATUS: test=t1\nINSTRUMENTATION_STATUS_CODE: 1\n"
                "INSTRUMENTATION_STATUS: class=C\nINSTRUMENTATION_STATUS: test=t1\nINSTRUMENTATION_STATUS_CODE: -3\n"
                "INSTRUMENTATION_RESULT: stream=\nOK (0 tests)\nINSTRUMENTATION_CODE: -1\n",
                "INSTRUMENTATION_STATUS: class=C\nINSTRUMENTATION_STATUS: test=t1\nINSTRUMENTATION_STATUS_CODE: 1\n"
                "INSTRUMENTATION_RESULT: shortMsg=Process crashed.\nINSTRUMENTATION_CODE: 0\n",
                "INSTRUMENTATION_RESULT: stream=\nOK (0 tests)\nINSTRUMENTATION_CODE: -1\n",
            ):
                parsed_bad = vma.parse_am_instrument_raw_log(bad_stream)
                self.assertFalse(parsed_bad["ok"], msg=f"Expected fail-closed for stream: {bad_stream!r}")
                self.assertNotEqual(parsed_bad["status"], "passed")

    def test_zero_fstring_backslashes_and_stdlib_only_imports(self) -> None:
        stdlib_allowed = {
            "__future__",
            "argparse",
            "ast",
            "contextlib",
            "datetime",
            "hashlib",
            "io",
            "json",
            "os",
            "pathlib",
            "re",
            "sys",
            "tempfile",
            "typing",
            "unittest",
            "verify_mobile_artifact_bound_evidence",
            "xml",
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
