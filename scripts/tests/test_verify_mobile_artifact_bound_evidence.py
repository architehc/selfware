#!/usr/bin/env python3
"""Stdlib-only unit tests for `scripts/verify_mobile_artifact_bound_evidence.py` (`P1 #9` / `MS8`).

100% Python 3.9+ standard library only (`python3 -m venv --without-pip` safe, zero f-string backslashes).
"""

from __future__ import annotations

import ast
import contextlib
import io
import os
import pathlib
import sys
import tempfile
import unittest
from typing import Dict

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_mobile_artifact_bound_evidence as vma  # noqa: E402


def _make_synthetic_repo(root: pathlib.Path, *, pkg_ios_ver: int = 17) -> None:
    """Populate a minimal synthetic repository tree matching all `v0.9.21` contracts."""
    (root / "Cargo.toml").write_text(
        '[package]\nname = "selfware"\nversion = "0.9.21"\nedition = "2021"\n',
        encoding="utf-8",
    )
    mobile_cargo = root / "crates" / "selfware-mobile" / "Cargo.toml"
    mobile_cargo.parent.mkdir(parents=True, exist_ok=True)
    mobile_cargo.write_text(
        '[package]\nname = "selfware-mobile"\nversion = "0.9.21"\nedition = "2021"\n',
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
        'android {\n    defaultConfig {\n        versionCode = 921\n        versionName = "0.9.21"\n    }\n}\n',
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
        '    MARKETING_VERSION: "0.9.21"\n'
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
        "# Selfware Mobile Substrate v0.9.21 (iOS 17.0+ & Android 10+)\n\n"
        "Binds to the `3`-symbol C99 ABI and `2` `JNIEXPORT` bridge functions.\n",
        encoding="utf-8",
    )


def _make_four_artifacts(base_dir: pathlib.Path) -> Dict[str, pathlib.Path]:
    apk = base_dir / "selfware-substrate-arm64-debug.apk"
    test_apk = base_dir / "selfware-substrate-arm64-debug-androidTest.apk"
    ipa = base_dir / "SelfwareSubstrate.ipa"
    xcfw = base_dir / "SelfwareCore.xcframework"

    apk.write_bytes(b"PK\x03\x04-valid-arm64-debug-apk-payload-v0.9.21")
    test_apk.write_bytes(b"PK\x03\x04-valid-arm64-androidTest-apk-payload-v0.9.21")
    ipa.write_bytes(b"PK\x03\x04-valid-signed-ios-ipa-payload-v0.9.21")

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
    def test_live_repository_contracts_pass_146_c99_110_jni_v0920(self) -> None:
        res = vma.check_all_repo_contracts(REPO_ROOT, require_package_swift_ios17=True)
        self.assertTrue(res["ok"], msg=f"Live repo contracts failed: {res}")

        abi = res["abi_and_readme_parity"]
        self.assertTrue(abi["headers_byte_identical"])
        self.assertEqual(abi["c99_header_symbol_count"], 146)
        self.assertEqual(abi["rust_ffi_symbol_count"], 146)
        self.assertEqual(abi["jni_export_count"], 110)

        ver = res["version_alignment"]
        self.assertEqual(ver["cargo_toml_version"], "0.9.21")
        self.assertEqual(ver["mobile_cargo_toml_version"], "0.9.21")
        self.assertTrue(ver["project_yml_marketing_versions"])
        self.assertEqual(set(ver["project_yml_marketing_versions"]), {"0.9.21"})
        self.assertEqual(ver["android_gradle_version_name"], "0.9.21")
        self.assertEqual(ver["android_gradle_version_code"], 921)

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
            ":app:connectedDebugAndroidTest",
            "reactivecircus/android-emulator-runner@v2",
            "--required-artifacts apk,android_test_apk,xcframework",
        ):
            self.assertIn(required_snippet, ci_yml)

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
                "# Selfware Mobile Substrate v0.9.21 (iOS 17.0+)\n"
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
                proj_yml.read_text(encoding="utf-8").replace('MARKETING_VERSION: "0.9.21"', 'MARKETING_VERSION: "0.10.0"'),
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

            # Mismatched versionCode (920 vs 921) or missing versionName in build.gradle.kts fails closed
            _make_synthetic_repo(root, pkg_ios_ver=17)
            gradle_kts = root / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build.gradle.kts"
            gradle_kts.write_text(
                'android {\n    defaultConfig {\n        versionCode = 920\n        versionName = "0.9.21"\n    }\n}\n',
                encoding="utf-8",
            )
            bad_code = vma.verify_version_alignment(root)
            self.assertFalse(bad_code["ok"])
            self.assertTrue(any("android_gradle_versionCode_mismatch" in e for e in bad_code["errors"]))

            gradle_kts.write_text(
                'android {\n    defaultConfig {\n        versionCode = 921\n    }\n}\n',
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
