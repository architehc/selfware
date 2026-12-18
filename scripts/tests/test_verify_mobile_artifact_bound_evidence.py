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
    """Populate a minimal synthetic repository tree matching all `v0.9.22` contracts."""
    (root / "Cargo.toml").write_text(
        '[package]\nname = "selfware"\nversion = "0.9.22"\nedition = "2021"\n',
        encoding="utf-8",
    )
    mobile_cargo = root / "crates" / "selfware-mobile" / "Cargo.toml"
    mobile_cargo.parent.mkdir(parents=True, exist_ok=True)
    mobile_cargo.write_text(
        '[package]\nname = "selfware-mobile"\nversion = "0.9.22"\nedition = "2021"\n',
        encoding="utf-8",
    )

    c_hdr = (
        "/* Comment mentioning sw_mobile_fake_in_comment(void) must be ignored */\n"
        "// Line comment sw_mobile_line_comment(void)\n"
        "#include <stdint.h>\n"
        "typedef int32_t (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);\n"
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
        '        versionCode = 922\n'
        '        versionName = "0.9.22"\n'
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
        '    MARKETING_VERSION: "0.9.22"\n'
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
        "# Selfware Mobile Substrate v0.9.22 (iOS 17.0+ & Android 10+)\n\n"
        "Binds to the `3`-symbol C99 ABI and `2` `JNIEXPORT` bridge functions across a 28-widget renderer.\n",
        encoding="utf-8",
    )

    store_dir = root / "mobile" / "store-submission"
    (store_dir / "android").mkdir(parents=True, exist_ok=True)
    (store_dir / "ios").mkdir(parents=True, exist_ok=True)
    (store_dir / "README.md").write_text(
        "# Store Submission v0.9.22 (`iOS 17.0+`)\n"
        'MARKETING_VERSION = "0.9.22", IPHONEOS_DEPLOYMENT_TARGET = "17.0", versionCode = 922.\n'
        "146-symbol C99 ABI (`146` JNI exports).\n",
        encoding="utf-8",
    )
    (store_dir / "android" / "play_store_metadata.md").write_text(
        "> **Release Version:** `0.9.22` (`versionCode = 922`)\n"
        "`146` C99 exports + `146` JNI exports.\n",
        encoding="utf-8",
    )
    (store_dir / "android" / "play_store_manifest_checklist.md").write_text(
        '| `versionName` / `versionCode` | `"0.9.22"` / `922` | `MARKETING_VERSION = "0.9.22"` (`iOS 17.0+`) |\n'
        "`146` C99 exports / `146` JNI exports.\n",
        encoding="utf-8",
    )
    (store_dir / "ios" / "app_store_connect_metadata.md").write_text(
        '> **Release Version:** `0.9.22` (`MARKETING_VERSION = "0.9.22"`)\n'
        "> **Minimum iOS:** `17.0`\n"
        "`146` C99 exports / `146` JNI exports.\n",
        encoding="utf-8",
    )


def _make_four_artifacts(base_dir: pathlib.Path) -> Dict[str, pathlib.Path]:
    apk = base_dir / "selfware-substrate-arm64-debug.apk"
    test_apk = base_dir / "selfware-substrate-arm64-debug-androidTest.apk"
    ipa = base_dir / "SelfwareSubstrate.ipa"
    xcfw = base_dir / "SelfwareCore.xcframework"

    apk.write_bytes(b"PK\x03\x04-valid-arm64-debug-apk-payload-v0.9.22")
    test_apk.write_bytes(b"PK\x03\x04-valid-arm64-androidTest-apk-payload-v0.9.22")
    ipa.write_bytes(b"PK\x03\x04-valid-signed-ios-ipa-payload-v0.9.22")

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
    def test_live_repository_contracts_pass_146_c99_146_jni_v0921(self) -> None:
        res = vma.check_all_repo_contracts(REPO_ROOT, require_package_swift_ios17=True)
        self.assertTrue(res["ok"], msg=f"Live repo contracts failed: {res}")

        abi = res["abi_and_readme_parity"]
        self.assertTrue(abi["headers_byte_identical"])
        self.assertTrue(abi["sw_mobile_token_callback_v2_int32_verified"])
        self.assertEqual(abi["c99_header_symbol_count"], 146)
        self.assertEqual(abi["rust_ffi_symbol_count"], 146)
        self.assertEqual(abi["jni_export_count"], 146)
        self.assertTrue(abi["readme_documented_widget_counts"])
        self.assertEqual(set(abi["readme_documented_widget_counts"]), {28})

        hygiene = res["xcode_project_hygiene"]
        self.assertTrue(hygiene["ok"])
        self.assertFalse(hygiene["exists_on_disk"])
        self.assertFalse(hygiene["git_tracked"])

        ver = res["version_alignment"]
        self.assertEqual(ver["cargo_toml_version"], "0.9.22")
        self.assertEqual(ver["selfware_mobile_cargo_toml_version"], "0.9.22")
        self.assertTrue(ver["project_yml_marketing_versions"])
        self.assertEqual(set(ver["project_yml_marketing_versions"]), {"0.9.22"})
        self.assertEqual(ver["android_gradle_version_name"], "0.9.22")
        self.assertEqual(ver["android_gradle_version_code"], 922)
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
            "--expected-artifact-sha256",
            "reactivecircus/android-emulator-runner@v2",
            "--required-artifacts apk,android_test_apk,xcframework",
            "cargo test --lib evolve::server::device_mesh",
            "cargo test --lib cli::mobile_cmd",
            "cargo test --lib agent::tool_dispatch::tests::e2e_normal_mode_agent_originates_mesh_approvals",
            "if: always()",
            "rm -rf mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj",
        ):
            self.assertIn(required_snippet, ci_yml)
        # Connected emulator job must NEVER rebuild/reinstall over staged APKs or hardcode --outcome ...=passed literals.
        self.assertNotIn(":app:connectedDebugAndroidTest", ci_yml)
        self.assertNotIn("--outcome ", ci_yml)

        proj_yml_text = (
            REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrateApp" / "project.yml"
        ).read_text(encoding="utf-8")
        self.assertIn("DEAD_CODE_STRIPPING: false", proj_yml_text)
        self.assertIn("-Wl,-force_load,$(SELFWARE_XCFRAMEWORK_SIM_LIB)", proj_yml_text)
        self.assertIn("-Wl,-force_load,$(SELFWARE_XCFRAMEWORK_IOS_LIB)", proj_yml_text)
        tests_sec = proj_yml_text.split("  SelfwareSubstrateTests:", 1)[1]
        self.assertNotIn("-force_load", tests_sec)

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
                "# Selfware Mobile Substrate v0.9.22 (iOS 17.0+)\n"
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
                proj_yml.read_text(encoding="utf-8").replace('MARKETING_VERSION: "0.9.22"', 'MARKETING_VERSION: "0.10.0"'),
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
                ("versionCode = 922", "versionCode = 915", "android_gradle_versionCode_mismatch"),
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

            _make_synthetic_repo(root, pkg_ios_ver=17)
            gradle_kts.write_text(
                'android {\n    defaultConfig {\n        minSdk = 29\n        targetSdk = 35\n        versionCode = 922\n    }\n}\n',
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
            digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}

            valid_receipt = {
                "status": "passed",
                "verified": True,
                "executed_tests": 24,
                "passed_tests": 24,
                "failed_tests": 0,
                "error_tests": 0,
                "skipped_tests": 0,
                "artifacts": {k: {"sha256": sha} for k, sha in digests.items()},
                "expected_artifact_sha256s": dict(digests),
                "browserstack_outcome": "passed",
                "simulator_outcome": "passed",
                "android_tests_passed": True,
                "ios_tests_passed": True,
                "ci_parity_suite_passed": True,
                "outcomes": {
                    "android_connected_junit": "passed",
                    "ios_simulator_xctest": "passed",
                },
                "suite_evidence": {
                    "android_connected_junit": {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 10,
                        "passed_tests": 10,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "artifact_sha256s": dict(digests),
                        "evidence_source": "junit_xml:TEST-installed-artifact-androidTest.xml",
                    },
                    "ios_simulator_xctest": {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 14,
                        "passed_tests": 14,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "artifact_sha256s": dict(digests),
                        "evidence_source": "json_evidence:ios_validation_evidence.json",
                    },
                },
            }
            res_ok = vma.verify_receipt_bound_to_artifacts(
                valid_receipt,
                arts,
                expected_artifact_sha256s=digests,
            )
            self.assertTrue(res_ok["ok"], msg=str(res_ok))
            self.assertEqual(res_ok["decision"], vma.DECISION_CERTIFIED_RELEASE)

            # P2 #10d: Bare {"status": "passed"}, {"ui_tests_passed": True}, and {"outcomes": {"suite": "passed"}}
            # without positive measured test execution counts MUST fail closed!
            for bare_shortcut in (
                {"artifacts": dict(digests), "status": "passed"},
                {"artifacts": dict(digests), "ui_tests_passed": True},
                {"artifacts": dict(digests), "status": "passed", "ui_tests_passed": True},
                {"artifacts": dict(digests), "outcomes": {"suite": "passed"}},
                {
                    "artifacts": dict(digests),
                    "browserstack_outcome": "passed",
                    "android_tests_passed": True,
                    "ios_tests_passed": True,
                },
            ):
                r_bare = vma.verify_receipt_bound_to_artifacts(bare_shortcut, arts)
                self.assertFalse(r_bare["ok"], msg=f"Expected fail-closed on bare shortcut: {bare_shortcut}")
                self.assertEqual(r_bare["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)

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
            digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}
            receipt_file = base / "ci_receipt.json"

            junit_file = base / "TEST-emu.xml"
            junit_file.write_text(
                '<testsuite name="EmuSuite" tests="4" failures="0" errors="0" skipped="0">'
                '<testcase classname="EmuSuite" name="t1" time="0.1"/>'
                "</testsuite>\n",
                encoding="utf-8",
            )
            sim_json = base / "ios_sim.json"
            sim_json.write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 6,
                        "passed_tests": 6,
                        "failed_tests": 0,
                        "failures": 0,
                        "errors": 0,
                        "skipped_tests": 0,
                    }
                ),
                encoding="utf-8",
            )

            # P2 #10d: Manual --outcome fabrication MUST fail closed!
            rc_manual = vma.main(
                [
                    "--emit-receipt",
                    str(base / "fabricated_receipt.json"),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--outcome",
                    "android_emulator=passed",
                ]
            )
            self.assertEqual(rc_manual, 1)
            self.assertFalse((base / "fabricated_receipt.json").exists())

            # --emit-receipt without measured --suite-evidence / --junit-xml MUST fail closed!
            rc_unmeasured = vma.main(
                [
                    "--emit-receipt",
                    str(base / "unmeasured_receipt.json"),
                    "--artifact",
                    f"apk={arts['apk']}",
                ]
            )
            self.assertEqual(rc_unmeasured, 1)

            # Unsigned CI subset (apk + android_test_apk + xcframework, no ipa) from real JUnit + JSON + expected SHA-256s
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
                    "--expected-artifact-sha256",
                    f"apk={digests['apk']}",
                    "--expected-artifact-sha256",
                    f"android_test_apk={digests['android_test_apk']}",
                    "--expected-artifact-sha256",
                    f"xcframework={digests['xcframework']}",
                    "--junit-xml",
                    f"android_emulator={junit_file}",
                    "--suite-evidence",
                    f"ios_simulator={sim_json}",
                ]
            )
            self.assertEqual(rc_emit, 0)
            emitted_obj = json.loads(receipt_file.read_text(encoding="utf-8"))
            self.assertEqual(emitted_obj["executed_tests"], 10)
            self.assertEqual(emitted_obj["passed_tests"], 10)
            self.assertEqual(emitted_obj["failed_tests"], 0)
            self.assertIn("suite_evidence", emitted_obj)
            self.assertEqual(
                emitted_obj["suite_evidence"]["android_emulator"]["executed_tests"],
                4,
            )
            self.assertEqual(
                emitted_obj["suite_evidence"]["ios_simulator"]["passed_tests"],
                6,
            )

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

            # Mismatched --expected-artifact-sha256 MUST fail closed!
            wrong_sha = "a" * 64 if digests["apk"] != ("a" * 64) else ("b" * 64)
            rc_bad_exp = vma.main(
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
                    "--expected-artifact-sha256",
                    f"apk={wrong_sha}",
                ]
            )
            self.assertEqual(rc_bad_exp, 1)

            # Explicit 3-artifact CI gate with matching --expected-artifact-sha256 passes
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
                    "--expected-artifact-sha256",
                    f"apk={digests['apk']}",
                    "--expected-artifact-sha256",
                    f"android_test_apk={digests['android_test_apk']}",
                    "--expected-artifact-sha256",
                    f"xcframework={digests['xcframework']}",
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

            # Upstream host build receipt (no --upstream-apk-manifest) + downstream connected receipt (with --upstream-apk-manifest) both emit & verify cleanly
            host_build_receipt = base / "android_apk_build_receipt.json"
            self.assertEqual(
                vma.main(
                    [
                        "--emit-receipt",
                        str(host_build_receipt),
                        "--artifact",
                        f"apk={arts['apk']}",
                        "--artifact",
                        f"android_test_apk={arts['android_test_apk']}",
                        "--expected-artifact-sha256",
                        f"apk={apk_sha}",
                        "--expected-artifact-sha256",
                        f"android_test_apk={test_apk_sha}",
                        "--derive-outcomes-from-junit",
                        f"android_jvm_unit_tests={junit_out.parent}",
                    ]
                ),
                0,
            )
            self.assertEqual(
                vma.main(
                    [
                        "--verify-receipt",
                        str(host_build_receipt),
                        "--required-artifacts",
                        "apk,android_test_apk",
                        "--artifact",
                        f"apk={arts['apk']}",
                        "--artifact",
                        f"android_test_apk={arts['android_test_apk']}",
                        "--expected-artifact-sha256",
                        f"apk={apk_sha}",
                        "--expected-artifact-sha256",
                        f"android_test_apk={test_apk_sha}",
                    ]
                ),
                0,
            )
            unified_ci_receipt = base / "mobile_ci_artifact_bound_receipt.json"
            self.assertEqual(
                vma.main(
                    [
                        "--emit-receipt",
                        str(unified_ci_receipt),
                        "--artifact",
                        f"apk={arts['apk']}",
                        "--artifact",
                        f"android_test_apk={arts['android_test_apk']}",
                        "--expected-artifact-sha256",
                        f"apk={apk_sha}",
                        "--expected-artifact-sha256",
                        f"android_test_apk={test_apk_sha}",
                        "--upstream-apk-manifest",
                        str(manifest_path),
                        "--derive-outcomes-from-json",
                        f"android_jvm_unit_tests={host_build_receipt}",
                        "--derive-outcomes-from-json",
                        f"android_connected_emulator_tests={ev_out}",
                        "--derive-outcomes-from-junit",
                        f"android_connected_emulator_junit={junit_out.parent}",
                    ]
                ),
                0,
            )
            self.assertEqual(
                vma.main(
                    [
                        "--verify-receipt",
                        str(unified_ci_receipt),
                        "--required-artifacts",
                        "apk,android_test_apk",
                        "--artifact",
                        f"apk={arts['apk']}",
                        "--artifact",
                        f"android_test_apk={arts['android_test_apk']}",
                        "--expected-artifact-sha256",
                        f"apk={apk_sha}",
                        "--expected-artifact-sha256",
                        f"android_test_apk={test_apk_sha}",
                        "--upstream-apk-manifest",
                        str(manifest_path),
                    ]
                ),
                0,
            )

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

            # Missing pre-test OR post-test device SHA-256 when --upstream-apk-manifest is supplied fails closed!
            for missing_side_args in (
                ["--pre-test-device-sha256", str(pre_sha)],
                ["--post-test-device-sha256", str(post_sha)],
                [],
            ):
                ev_missing = base / "evidence_missing_pre_or_post.json"
                rc_missing = vma.main(
                    [
                        "--parse-am-instrument-log",
                        str(raw_pass_log),
                        "--write-connected-evidence-json",
                        str(ev_missing),
                        "--upstream-apk-manifest",
                        str(manifest_path),
                    ]
                    + missing_side_args
                )
                self.assertEqual(rc_missing, 1)
                self.assertFalse(json.loads(ev_missing.read_text(encoding="utf-8"))["verified"])

            # JSON evidence with upstream_manifest_artifacts but missing pre_test_installed_sha256 or post_test_installed_sha256 fails closed!
            incomplete_dev_json = base / "incomplete_device_evidence.json"
            incomplete_dev_json.write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 2,
                        "passed_tests": 2,
                        "failed_tests": 0,
                        "installed_device_apk_sha256": apk_sha,
                        "installed_device_test_apk_sha256": test_apk_sha,
                        "pre_test_installed_sha256": apk_sha,
                        "upstream_manifest_artifacts": {
                            "apk": {"sha256": apk_sha},
                            "android_test_apk": {"sha256": test_apk_sha},
                        },
                    }
                ),
                encoding="utf-8",
            )
            inc_res = vma.derive_outcome_from_json_path(incomplete_dev_json)
            self.assertEqual(inc_res["status"], "failed")
            self.assertFalse(inc_res["verified"])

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

    def test_p1_7a_p2_10d_10e_callback_typedef_store_docs_xcodeproj_and_full_receipt_gates(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            root = pathlib.Path(td)
            _make_synthetic_repo(root, pkg_ios_ver=17)

            # 1. P1 #7a: Regressing SwMobileTokenCallbackV2 from int32_t to bool fails closed!
            crate_hdr = root / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h"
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
            orig_hdr = crate_hdr.read_text(encoding="utf-8")
            regressed_bool_hdr = orig_hdr.replace(
                "typedef int32_t (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);",
                "typedef bool (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);",
            )
            crate_hdr.write_text(regressed_bool_hdr, encoding="utf-8")
            ios_hdr.write_text(regressed_bool_hdr, encoding="utf-8")
            bool_res = vma.verify_header_and_abi_contracts(
                root,
                expected_c99_count=3,
                expected_jni_count=2,
            )
            self.assertFalse(bool_res["ok"])
            self.assertFalse(bool_res["sw_mobile_token_callback_v2_int32_verified"])
            self.assertTrue(
                any("regressed_bool_SwMobileTokenCallbackV2" in e for e in bool_res["errors"]),
                msg=str(bool_res),
            )
            crate_hdr.write_text(orig_hdr, encoding="utf-8")
            ios_hdr.write_text(orig_hdr, encoding="utf-8")

            # 2. P2 #10e: Stale versions (0.9.15, 0.9.17, 0.9.20) or versionCode = 1 in mobile/store-submission/*.md fail closed!
            for rel_doc, stale_body, expected_err in (
                (
                    "mobile/store-submission/README.md",
                    '# Store Pack v0.9.15 (`iOS 17.0+`)\nMARKETING_VERSION = "0.9.15", versionCode = 915\n',
                    "store_doc_stale_or_conflicting_versions:mobile/store-submission/README.md",
                ),
                (
                    "mobile/store-submission/android/play_store_metadata.md",
                    "> **Release Version:** `0.9.21` (`versionCode = 1`)\n",
                    "store_doc_versionCode_mismatch:mobile/store-submission/android/play_store_metadata.md",
                ),
                (
                    "mobile/store-submission/android/play_store_manifest_checklist.md",
                    '| `versionName` / `versionCode` | `"0.9.17"` / `917` | `MARKETING_VERSION = "0.9.17"` (`iOS 17.0+`) |\n',
                    "store_doc_stale_or_conflicting_versions:mobile/store-submission/android/play_store_manifest_checklist.md",
                ),
                (
                    "mobile/store-submission/ios/app_store_connect_metadata.md",
                    '> **Release Version:** `0.9.17` (`MARKETING_VERSION = "0.9.17"`)\n> **Minimum iOS:** `17.0`\n',
                    "store_doc_stale_or_conflicting_versions:mobile/store-submission/ios/app_store_connect_metadata.md",
                ),
            ):
                _make_synthetic_repo(root, pkg_ios_ver=17)
                doc_p = root / rel_doc
                doc_p.write_text(stale_body, encoding="utf-8")
                ver_res = vma.verify_version_alignment(root)
                self.assertFalse(ver_res["ok"], msg=f"Expected fail-closed for {rel_doc}")
                self.assertTrue(
                    any(expected_err in e for e in ver_res["errors"]),
                    msg=str(ver_res),
                )

            # 3. P2 #10e: Dirty / generated SelfwareSubstrate.xcodeproj fails closed unless --allow-generated-xcodeproj is set!
            _make_synthetic_repo(root, pkg_ios_ver=17)
            xcodeproj_dir = root / "mobile" / "ios" / "SelfwareSubstrateApp" / "SelfwareSubstrate.xcodeproj"
            xcodeproj_dir.mkdir(parents=True, exist_ok=True)
            (xcodeproj_dir / "project.pbxproj").write_text("// !$*UTF8*$!\n", encoding="utf-8")
            dirty_hyg = vma.verify_xcode_project_hygiene(root, allow_generated_xcodeproj=False)
            self.assertFalse(dirty_hyg["ok"])
            self.assertTrue(any("untracked_or_generated_xcodeproj_present" in e for e in dirty_hyg["errors"]))
            allowed_hyg = vma.verify_xcode_project_hygiene(root, allow_generated_xcodeproj=True)
            self.assertTrue(allowed_hyg["ok"])

            # 4. P2 #10d: Bare {"status": "passed"} and {"ui_tests_passed": true} in JSON evidence fail closed,
            # while a complete 4-artifact release receipt emitted from real JUnit XML + measured counts + expected SHA-256s passes!
            for bare_label, bare_payload in (
                ("bare_status_passed", {"status": "passed"}),
                ("bare_ui_tests_passed", {"ui_tests_passed": True}),
            ):
                bp = root / f"{bare_label}.json"
                bp.write_text(json.dumps(bare_payload), encoding="utf-8")
                bres = vma.derive_outcome_from_json_path(bp)
                self.assertNotEqual(bres["status"], "passed")
                self.assertFalse(bres["verified"])

            arts = _make_four_artifacts(root)
            digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}
            junit_xml = root / "TEST-full-release.xml"
            junit_xml.write_text(
                '<testsuite name="ReleaseAndroidSuite" tests="5" failures="0" errors="0" skipped="0">'
                '<testcase classname="ReleaseAndroidSuite" name="t1" time="0.2"/>'
                "</testsuite>\n",
                encoding="utf-8",
            )
            ios_measured_json = root / "ios_release_measured.json"
            ios_measured_json.write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 12,
                        "passed_tests": 12,
                        "failed_tests": 0,
                        "failures": 0,
                        "errors": 0,
                        "skipped_tests": 0,
                        "artifacts": {
                            "ipa": {"sha256": digests["ipa"]},
                            "xcframework": {"sha256": digests["xcframework"]},
                        },
                    }
                ),
                encoding="utf-8",
            )
            full_receipt = root / "full_release_receipt.json"
            rc_full_emit = vma.main(
                [
                    "--emit-receipt",
                    str(full_receipt),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"ipa={arts['ipa']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                    "--expected-artifact-sha256",
                    f"apk={digests['apk']}",
                    "--expected-artifact-sha256",
                    f"android_test_apk={digests['android_test_apk']}",
                    "--expected-artifact-sha256",
                    f"ipa={digests['ipa']}",
                    "--expected-artifact-sha256",
                    f"xcframework={digests['xcframework']}",
                    "--derive-outcomes-from-junit",
                    f"android_junit={junit_xml}",
                    "--derive-outcomes-from-json",
                    f"ios_xctest={ios_measured_json}",
                ]
            )
            self.assertEqual(rc_full_emit, 0)
            rc_full_verify = vma.main(
                [
                    "--verify-receipt",
                    str(full_receipt),
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"ipa={arts['ipa']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                    "--expected-artifact-sha256",
                    f"apk={digests['apk']}",
                    "--expected-artifact-sha256",
                    f"android_test_apk={digests['android_test_apk']}",
                    "--expected-artifact-sha256",
                    f"ipa={digests['ipa']}",
                    "--expected-artifact-sha256",
                    f"xcframework={digests['xcframework']}",
                ]
            )
            self.assertEqual(rc_full_verify, 0)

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
            "subprocess",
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
