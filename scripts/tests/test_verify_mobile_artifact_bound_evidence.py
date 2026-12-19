#!/usr/bin/env python3
"""Stdlib-only unit tests for `scripts/verify_mobile_artifact_bound_evidence.py` (`P1 #9` / `MS8`).

100% Python 3.9+ standard library only (`python3 -m venv --without-pip` safe, zero f-string backslashes).
"""

from __future__ import annotations

import ast
import contextlib
import hashlib
import io
import json
import os
import pathlib
import re
import struct
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from typing import Dict, List, Optional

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

    deploy_sh = root / "mobile" / "ios" / "deploy_iphone_x.sh"
    deploy_sh.parent.mkdir(parents=True, exist_ok=True)
    deploy_sh.write_text(
        "#!/usr/bin/env bash\n"
        "# Physical iPhone (iOS 17.0+, iPhone XS/XR or newer)\n"
        "IPHONEOS_DEPLOYMENT_TARGET=17.0\n",
        encoding="utf-8",
    )

    privacy_xcprivacy_xml = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n'
        '<plist version="1.0"><dict>\n'
        "  <key>NSPrivacyTracking</key><false/>\n"
        "  <key>NSPrivacyTrackingDomains</key><array/>\n"
        "  <key>NSPrivacyCollectedDataTypes</key><array/>\n"
        "  <key>NSPrivacyAccessedAPITypes</key><array>\n"
        "    <dict><key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategoryUserDefaults</string>"
        "<key>NSPrivacyAccessedAPITypeReasons</key><array><string>CA92.1</string></array></dict>\n"
        "    <dict><key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategoryDiskSpace</string>"
        "<key>NSPrivacyAccessedAPITypeReasons</key><array><string>E174.1</string><string>85F4.1</string></array></dict>\n"
        "    <dict><key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategoryFileTimestamp</string>"
        "<key>NSPrivacyAccessedAPITypeReasons</key><array><string>C617.1</string></array></dict>\n"
        "    <dict><key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategorySystemBootTime</string>"
        "<key>NSPrivacyAccessedAPITypeReasons</key><array><string>35F9.1</string></array></dict>\n"
        "  </array>\n"
        "</dict></plist>\n"
    )
    app_privacy = root / "mobile" / "ios" / "SelfwareSubstrateApp" / "Resources" / "PrivacyInfo.xcprivacy"
    app_privacy.parent.mkdir(parents=True, exist_ok=True)
    app_privacy.write_text(privacy_xcprivacy_xml, encoding="utf-8")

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
        "`146` C99 exports / `146` JNI exports.\n"
        "28 Pre-Compiled Native SwiftUI Widgets and 10 strictly local actions (InvokePeripheral).\n",
        encoding="utf-8",
    )
    (store_dir / "SUBSTRATE_EXAMPLE_APPS.md").write_text(
        "# Selfware Substrate — 10-App Showcase Catalog\n"
        "> **Release Version:** `0.9.22` (`146` C99 exports / `146` JNI exports)\n"
        "- **28 Pre-Compiled Native `UiNodeKind` Widgets:** `VStack`, `Grid`, `SuggestionChips`, `KanbanBoard`, `FlashcardDeck`.\n"
        "- **10 Closed Local SWL Actions (`SwlAction`):** `AppendRecord`, `InvokePeripheral`.\n",
        encoding="utf-8",
    )
    (store_dir / "compose_store_assets.py").write_text(
        '"""Selfware Store Asset Composer v0.9.22 (28 native widgets, 10 local SWL actions)."""\n'
        'RELEASE_VERSION = "0.9.22"\n'
        "NATIVE_WIDGET_COUNT = 28\n"
        "LOCAL_SWL_ACTION_COUNT = 10\n",
        encoding="utf-8",
    )
    (store_dir / "ios" / "PrivacyInfo.xcprivacy").write_text(privacy_xcprivacy_xml, encoding="utf-8")


SYNTHETIC_APK_CERT_DER = b"\x30\x82\x01\x0aselfware-mobile-v2-v3-test-x509-der-certificate"


def _u32_prefixed(payload: bytes) -> bytes:
    return struct.pack("<I", len(payload)) + payload


def _build_synthetic_signed_apk_bytes(
    cert_der: bytes,
    payload_tag: bytes,
    *,
    scheme_id: int = 0x7109871A,
    include_signature: bool = True,
    sig_algo_id: int = 0x0103,
    sig_bytes: bytes = b"\x30\x45\x02\x21\x01" * 4,
    extra_scheme_pair: Optional[ bytes ] = None,
) -> bytes:
    """Construct a valid ZIP archive embedding an APK Signature Scheme v2/v3 block for `cert_der`."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_STORED) as zf:
        zf.writestr("AndroidManifest.xml", b"<manifest package='design.selfware.substrate'/>")
        zf.writestr("lib/arm64-v8a/libselfware_mobile.so", b"\x7fELF-arm64-core-" + payload_tag)
        zf.writestr("lib/arm64-v8a/libselfware_mobile_jni.so", b"\x7fELF-arm64-jni-" + payload_tag)
    raw_zip = buf.getvalue()
    eocd_pos = raw_zip.rfind(b"PK\x05\x06")
    cd_offset = struct.unpack_from("<I", raw_zip, eocd_pos + 16)[0]

    digests = _u32_prefixed(_u32_prefixed(struct.pack("<I", sig_algo_id) + _u32_prefixed(b"\xaa" * 32)))
    certs = _u32_prefixed(_u32_prefixed(cert_der))
    attrs = _u32_prefixed(b"")
    signed_data = _u32_prefixed(digests + certs + attrs)
    if include_signature:
        one_sig_record = _u32_prefixed(struct.pack("<I", sig_algo_id) + _u32_prefixed(sig_bytes))
        sigs = _u32_prefixed(one_sig_record)
    else:
        sigs = _u32_prefixed(b"")
    pub_key = _u32_prefixed(b"\x30\x59\x30\x13selfware-test-spki-pubkey")

    if scheme_id in (0xF05368C0, 0x1B93AD61):
        # APK Signature Scheme v3 / v3.1 signer includes [uint32 minSdk][uint32 maxSdk] between signed_data and signatures
        sdk_range = struct.pack("<II", 29, 35)
        first_signer = _u32_prefixed(signed_data + sdk_range + sigs + pub_key)
    else:
        first_signer = _u32_prefixed(signed_data + sigs + pub_key)
    scheme_value = _u32_prefixed(first_signer)

    pair_body = struct.pack("<I", scheme_id) + scheme_value
    pairs = struct.pack("<Q", len(pair_body)) + pair_body
    if extra_scheme_pair is not None:
        pairs = pairs + extra_scheme_pair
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
    base_dir.mkdir(parents=True, exist_ok=True)
    apk = base_dir / "selfware-substrate-arm64-debug.apk"
    test_apk = base_dir / "selfware-substrate-arm64-debug-androidTest.apk"
    ipa = base_dir / "SelfwareSubstrate.ipa"
    xcfw = base_dir / "SelfwareCore.xcframework"

    apk.write_bytes(_build_synthetic_signed_apk_bytes(SYNTHETIC_APK_CERT_DER, b"arm64-debug-v0.9.22"))
    test_apk.write_bytes(
        _build_synthetic_signed_apk_bytes(SYNTHETIC_APK_CERT_DER, b"arm64-androidTest-v0.9.22")
    )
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
            "reactivecircus/android-emulator-runner@a421e43855164a8197daf9d8d40fe71c6996bb0d # v2",
            "--required-artifacts apk,android_test_apk,xcframework",
            "--require-release-grade-evidence",
            "--session-log",
            "IOS_PREEXISTING_BACKUP_DIR",
            "cargo clippy --locked -p selfware-mobile --all-targets -- -D warnings",
            "cargo test --locked -p selfware-mobile --verbose",
            "cargo test --locked --lib evolve::server::device_mesh",
            "cargo test --locked --lib evolve::server::tests::",
            "cargo test --locked --lib evolve::server::phi_panel::tests::phi_approvals_roundtrip_bridges_pending_approval_broker",
            "cargo test --locked --lib cli::mobile_cmd",
            "cargo test --locked --lib agent::tool_dispatch::tests::e2e_normal_mode_agent_originates_mesh_approvals",
            "cargo test --locked --lib agent::tool_dispatch::tests::p0_2d_e2e_post_approval_toctou",
            "cargo test --locked --lib agent::tool_dispatch::tests::r4_fail_closed_in_unattended",
            "cargo test --locked --lib safety::jit_access::",
            "cargo test --locked --lib tools::patch_apply::",
            "cargo build --locked --release -p selfware-mobile",
            "build --locked --release -p selfware-mobile",
            "cargo build --locked --manifest-path crates/selfware-mobile/Cargo.toml --release",
            '"src/agent/**"',
            '"src/tools/**"',
            '"src/safety/**"',
            '"src/evolve/server.rs"',
            '"src/evolve/server/**"',
            "if: always()",
            "rm -rf mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj",
        ):
            self.assertIn(required_snippet, ci_yml)
        # Connected emulator job must NEVER rebuild/reinstall over staged APKs, hardcode --outcome ...=passed literals,
        # or double-count aggregate/JUnit duplicate suites in the unified receipt.
        self.assertNotIn(":app:connectedDebugAndroidTest", ci_yml)
        self.assertNotIn("--outcome ", ci_yml)
        self.assertNotIn("ios_swiftpm_and_simulator_tests", ci_yml)
        self.assertNotIn("android_connected_emulator_junit", ci_yml)

        # Every GitHub Action `uses:` in mobile-ci.yml MUST be pinned to an immutable 40-hex commit SHA.
        uses_lines = [
            raw_line.strip()
            for raw_line in ci_yml.splitlines()
            if re.match(r"^\s*(?:-\s*)?uses:\s*", raw_line)
        ]
        self.assertGreaterEqual(len(uses_lines), 20)
        for u_line in uses_lines:
            self.assertRegex(
                u_line,
                r"uses:\s+[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}\b",
                msg=f"Unpinned GitHub Action reference in mobile-ci.yml: {u_line}",
            )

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

            valid_receipt = vma.seal_receipt_dict(
                {
                    "git_commit_sha": "1234567890abcdef1234567890abcdef12345678",
                    "status": "passed",
                    "verified": True,
                    "executed_tests": 24,
                    "passed_tests": 24,
                    "failed_tests": 0,
                    "error_tests": 0,
                    "skipped_tests": 0,
                    "log_sha256": "a" * 64,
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
                            "log_sha256": "b" * 64,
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
                            "log_sha256": "c" * 64,
                            "artifact_sha256s": dict(digests),
                            "evidence_source": "json_evidence:ios_validation_evidence.json",
                        },
                    },
                }
            )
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
                            {"id": "ios.s1", "status": "PASS", "executed_tests": 2, "passed_tests": 2, "failed_tests": 0},
                            {"id": "ios.s2", "status": "PASS", "executed_tests": 9, "passed_tests": 9, "failed_tests": 0},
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
                ("bool_passed_true", {"status": "passed", "verified": True, "executed_tests": 5, "passed": True, "failures": 0}),
                (
                    "unmeasured_pass_stages_report",
                    {
                        "overall_status": "PASS",
                        "verified": True,
                        "summary": {"total": 2, "passed": 2, "failed": 0, "skipped": 0},
                        "stages": [
                            {"id": "ios.s1", "status": "PASS"},
                            {"id": "ios.s2", "status": "PASS"},
                        ],
                    },
                ),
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

    def test_p1_p2_8_release_grade_session_logs_default_ios17_and_store_doc_contracts(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            root = pathlib.Path(td)
            _make_synthetic_repo(root, pkg_ios_ver=16)

            # 1. require_package_swift_ios17 defaults to True in Python API and CLI
            default_ios_res = vma.verify_ios_deployment_targets(root)
            self.assertFalse(default_ios_res["ok"])
            self.assertTrue(default_ios_res["require_package_swift_ios17"])
            self.assertFalse(vma.check_all_repo_contracts(root)["ok"])
            self.assertEqual(vma.main(["--repo-root", str(root), "--check-repo-contracts"]), 1)

            _make_synthetic_repo(root, pkg_ios_ver=17)
            self.assertTrue(vma.verify_ios_deployment_targets(root)["ok"])

            # 2. SUBSTRATE_EXAMPLE_APPS.md, compose_store_assets.py, and play_store_metadata.md contract gates
            for rel_doc, bad_content, expected_err in (
                (
                    "mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
                    "# Catalog v0.9.22\n- **24 Pre-Compiled Native Widgets:** `VStack`, `Grid`, `SuggestionChips`, `KanbanBoard`, `FlashcardDeck`\n"
                    "- **10 Closed Local SWL Actions:** `InvokePeripheral`\n",
                    "store_doc_widget_count_mismatch:mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
                ),
                (
                    "mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
                    "# Catalog v0.9.22\n- **28 Pre-Compiled Native Widgets:** `VStack`, `Grid`, `SuggestionChips`, `KanbanBoard`, `FlashcardDeck`\n"
                    "- **9 Closed Local SWL Actions:** `InvokePeripheral`\n",
                    "store_doc_swl_action_count_mismatch:mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
                ),
                (
                    "mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
                    "# Catalog v0.9.22\n- **28 Pre-Compiled Native Widgets:** `VStack`, `Grid`\n"
                    "- **10 Closed Local SWL Actions:** `AppendRecord`\n",
                    "store_doc_missing_widget_names:mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
                ),
                (
                    "mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md",
                    "# Catalog v0.9.22\n- **28 Pre-Compiled Native Widgets:** `VStack`, `Grid`, `SuggestionChips`, `KanbanBoard`, `FlashcardDeck`\n"
                    "- **10 Closed Local SWL Actions:** `AppendRecord`\n",
                    "store_doc_missing_swl_action_name:mobile/store-submission/SUBSTRATE_EXAMPLE_APPS.md:InvokePeripheral",
                ),
                (
                    "mobile/store-submission/compose_store_assets.py",
                    '"""Composer v0.9.22 (25 native widgets, 10 local SWL actions)."""\n',
                    "store_doc_widget_count_mismatch:mobile/store-submission/compose_store_assets.py",
                ),
                (
                    "mobile/store-submission/android/play_store_metadata.md",
                    "> **Release Version:** `0.9.22` (`versionCode = 922`)\nPair over local RFC-1918 LAN mTLS.\n",
                    "store_doc_stale_lan_mtls_claim:mobile/store-submission/android/play_store_metadata.md",
                ),
            ):
                _make_synthetic_repo(root, pkg_ios_ver=17)
                (root / rel_doc).write_text(bad_content, encoding="utf-8")
                bad_ver = vma.verify_version_alignment(root)
                self.assertFalse(bad_ver["ok"], msg=f"Expected fail-closed for {rel_doc}: {bad_content}")
                self.assertTrue(
                    any(expected_err in err for err in bad_ver["errors"]),
                    msg=f"Expected {expected_err} in {bad_ver['errors']}",
                )

            # 3. Release-grade receipt verification requires session_id, target/build identity, and verified session_log_sha256
            _make_synthetic_repo(root, pkg_ios_ver=17)
            arts = _make_four_artifacts(root)
            digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}
            junit_xml = root / "TEST-android.xml"
            junit_xml.write_text(
                '<testsuite name="AndroidRel" tests="4" failures="0" errors="0" skipped="0">'
                '<testcase classname="AndroidRel" name="t1" time="0.1"/>'
                "</testsuite>\n",
                encoding="utf-8",
            )
            android_log = root / "android_exec.log"
            android_log.write_text("INSTRUMENTATION_CODE: -1\nOK (4 tests)\n", encoding="utf-8")
            ios_log = root / "ios_exec.log"
            ios_log.write_text("Test Suite 'SelfwareSubstrateTests.xctest' passed\nExecuted 8 tests, with 0 failures\n", encoding="utf-8")
            ios_json = root / "ios_ev.json"
            ios_json.write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "session_id": "ios-sim-session-01",
                        "simulator_udid": "00008130-00112233445566",
                        "session_log_path": str(ios_log),
                        "executed_tests": 8,
                        "passed_tests": 8,
                        "failed_tests": 0,
                    }
                ),
                encoding="utf-8",
            )

            rel_receipt = root / "release_grade_receipt.json"
            rc_rel_emit = vma.main(
                [
                    "--emit-receipt",
                    str(rel_receipt),
                    "--require-release-grade-evidence",
                    "--session-id",
                    "rel-v0922-session-001",
                    "--build-id",
                    "gha-run-998877",
                    "--device-serial",
                    "emulator-5554",
                    "--session-log",
                    f"android_suite={android_log}",
                    "--session-log",
                    f"ios_suite={ios_log}",
                    "--artifact",
                    f"apk={arts['apk']}",
                    "--artifact",
                    f"android_test_apk={arts['android_test_apk']}",
                    "--artifact",
                    f"ipa={arts['ipa']}",
                    "--artifact",
                    f"xcframework={arts['xcframework']}",
                    "--derive-outcomes-from-junit",
                    f"android_suite={junit_xml}",
                    "--derive-outcomes-from-json",
                    f"ios_suite={ios_json}",
                ]
            )
            self.assertEqual(rc_rel_emit, 0)

            rc_rel_verify = vma.main(
                [
                    "--verify-receipt",
                    str(rel_receipt),
                    "--require-release-grade-evidence",
                    "--session-log",
                    f"android_suite={android_log}",
                    "--session-log",
                    f"ios_suite={ios_log}",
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
            self.assertEqual(rc_rel_verify, 0)

            # Tampering with execution log file after receipt emission fails closed!
            orig_log_text = android_log.read_text(encoding="utf-8")
            android_log.write_text(orig_log_text + "tampered line\n", encoding="utf-8")
            rc_tampered_log = vma.main(
                [
                    "--verify-receipt",
                    str(rel_receipt),
                    "--require-release-grade-evidence",
                    "--session-log",
                    f"android_suite={android_log}",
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
            self.assertEqual(rc_tampered_log, 1)
            android_log.write_text(orig_log_text, encoding="utf-8")

            # Receipt missing session_id, target/build identity, or session_log_sha256 fails closed under --require-release-grade-evidence
            loaded_rel = json.loads(rel_receipt.read_text(encoding="utf-8"))
            no_sid = dict(loaded_rel)
            no_sid.pop("session_id", None)
            for sv in no_sid["suite_evidence"].values():
                sv.pop("session_id", None)
            res_no_sid = vma.verify_receipt_bound_to_artifacts(
                no_sid,
                arts,
                require_release_grade_evidence=True,
            )
            self.assertFalse(res_no_sid["ok"])

            no_target = dict(loaded_rel)
            for tk in ("build_id", "simulator_udid", "device_udid", "device_serial"):
                no_target.pop(tk, None)
            for sv in no_target["suite_evidence"].values():
                for tk in ("build_id", "simulator_udid", "device_udid", "device_serial"):
                    sv.pop(tk, None)
            res_no_target = vma.verify_receipt_bound_to_artifacts(
                no_target,
                arts,
                require_release_grade_evidence=True,
            )
            self.assertFalse(res_no_target["ok"])

            no_log_sha = json.loads(rel_receipt.read_text(encoding="utf-8"))
            no_log_sha.pop("session_log_sha256", None)
            no_log_sha["suite_evidence"]["android_suite"].pop("session_log_sha256", None)
            res_no_log = vma.verify_receipt_bound_to_artifacts(
                no_log_sha,
                arts,
                require_release_grade_evidence=True,
            )
            self.assertFalse(res_no_log["ok"])

            # Boolean "passed": True in receipt fails closed unconditionally
            bool_passed_rec = json.loads(rel_receipt.read_text(encoding="utf-8"))
            bool_passed_rec["passed"] = True
            vma.seal_receipt_dict(bool_passed_rec)
            res_bool_passed = vma.verify_receipt_bound_to_artifacts(bool_passed_rec, arts)
            self.assertFalse(res_bool_passed["ok"])

    def test_concurrent8_mc1_mc2_mc6_mc8_bypass_closure_and_structural_yaml_gates(self) -> None:
        with tempfile.TemporaryDirectory() as td, contextlib.redirect_stdout(io.StringIO()):
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            digests = {k: vma.compute_artifact_sha256(p) for k, p in arts.items()}
            dummy_log = base / "dummy_exec.log"
            dummy_log.write_text("Executed 4 tests, with 0 failures\n", encoding="utf-8")
            dummy_log_sha = vma.measure_session_log_sha256(dummy_log)

            # 1. Exact reviewer bypass probe (`P1` Concurrent #8 & `MC-1`):
            # Calling emit_artifact_bound_receipt + verify_receipt_bound_to_artifacts on 4 dummy files
            # with outcomes={"unrelated_suite": "passed"} MUST return ok=False and full_four_artifact_release_certified=False!
            bypass_receipt_path = base / "bypass_probe_receipt.json"
            emitted_bypass = vma.emit_artifact_bound_receipt(
                bypass_receipt_path,
                arts,
                {"unrelated_suite": "passed"},
                suite_evidence={
                    "unrelated_suite": {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 4,
                        "passed_tests": 4,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "evidence_source": f"json_evidence:{dummy_log}",
                        "evidence_log_sha256": dummy_log_sha,
                    }
                },
                session_logs={"unrelated_suite": dummy_log},
            )
            self.assertNotEqual(emitted_bypass["status"], "passed")
            self.assertFalse(emitted_bypass["verified"])
            self.assertIn("non_canonical_suite_name:unrelated_suite", emitted_bypass.get("canonical_suite_errors", []))

            ver_bypass = vma.verify_receipt_bound_to_artifacts(emitted_bypass, arts)
            self.assertFalse(ver_bypass["ok"], msg=str(ver_bypass))
            self.assertFalse(ver_bypass["full_four_artifact_release_certified"], msg=str(ver_bypass))
            self.assertEqual(ver_bypass["decision"], vma.DECISION_BLOCKED_FAILED_SUITE)
            self.assertTrue(
                any("non_canonical_suite_name:unrelated_suite" in err for err in ver_bypass["errors"]),
                msg=str(ver_bypass["errors"]),
            )

            # Even a manually forged + validly HMAC-sealed receipt claiming status="passed" with outcomes={"unrelated_suite": "passed"} fails closed!
            forged_unrelated = vma.seal_receipt_dict(
                {
                    "schema_version": vma.SCHEMA_VERSION,
                    "git_commit_sha": "abcdef0123456789abcdef0123456789abcdef01",
                    "status": "passed",
                    "verified": True,
                    "executed_tests": 4,
                    "passed_tests": 4,
                    "failed_tests": 0,
                    "error_tests": 0,
                    "skipped_tests": 0,
                    "log_sha256": dummy_log_sha,
                    "artifacts": {k: {"sha256": sha} for k, sha in digests.items()},
                    "expected_artifact_sha256s": dict(digests),
                    "outcomes": {"unrelated_suite": "passed"},
                    "suite_evidence": {
                        "unrelated_suite": {
                            "status": "passed",
                            "verified": True,
                            "executed_tests": 4,
                            "passed_tests": 4,
                            "failed_tests": 0,
                            "error_tests": 0,
                            "skipped_tests": 0,
                            "log_sha256": dummy_log_sha,
                            "artifact_sha256s": dict(digests),
                            "evidence_source": "json_evidence:probe.json",
                        }
                    },
                }
            )
            ver_forged_unrelated = vma.verify_receipt_bound_to_artifacts(forged_unrelated, arts)
            self.assertFalse(ver_forged_unrelated["ok"])
            self.assertFalse(ver_forged_unrelated["full_four_artifact_release_certified"])

            # Missing required iOS canonical suite or JVM-only Android suite on 4-artifact release also fails closed!
            jvm_only_four_art = vma.seal_receipt_dict(
                {
                    "schema_version": vma.SCHEMA_VERSION,
                    "git_commit_sha": "abcdef0123456789abcdef0123456789abcdef01",
                    "status": "passed",
                    "verified": True,
                    "executed_tests": 12,
                    "passed_tests": 12,
                    "failed_tests": 0,
                    "error_tests": 0,
                    "skipped_tests": 0,
                    "log_sha256": dummy_log_sha,
                    "artifacts": {k: {"sha256": sha} for k, sha in digests.items()},
                    "expected_artifact_sha256s": dict(digests),
                    "outcomes": {
                        "android_jvm_unit_tests": "passed",
                        "ios_simulator_tests": "passed",
                    },
                    "suite_evidence": {
                        "android_jvm_unit_tests": {
                            "status": "passed",
                            "verified": True,
                            "executed_tests": 6,
                            "passed_tests": 6,
                            "failed_tests": 0,
                            "error_tests": 0,
                            "skipped_tests": 0,
                            "log_sha256": dummy_log_sha,
                            "artifact_sha256s": dict(digests),
                            "evidence_source": "junit_xml:TEST-unit.xml",
                        },
                        "ios_simulator_tests": {
                            "status": "passed",
                            "verified": True,
                            "executed_tests": 6,
                            "passed_tests": 6,
                            "failed_tests": 0,
                            "error_tests": 0,
                            "skipped_tests": 0,
                            "log_sha256": dummy_log_sha,
                            "artifact_sha256s": dict(digests),
                            "evidence_source": "json_evidence:ios.json",
                        },
                    },
                }
            )
            ver_jvm_only = vma.verify_receipt_bound_to_artifacts(jvm_only_four_art, arts)
            self.assertFalse(ver_jvm_only["ok"])
            self.assertFalse(ver_jvm_only["full_four_artifact_release_certified"])
            self.assertTrue(
                any("missing_required_connected_android_suite_for_full_release" in e for e in ver_jvm_only["errors"]),
                msg=str(ver_jvm_only["errors"]),
            )

            # 2. Provenance & HMAC integrity seal gates: commit mismatch, missing skipped_tests, tampered seal, strict_provenance logs
            good_rec_path = base / "good_full_receipt.json"
            good_commit = "11223344556677889900aabbccddeeff00112233"
            good_emitted = vma.emit_artifact_bound_receipt(
                good_rec_path,
                arts,
                {
                    "android_connected_emulator_tests": "passed",
                    "ios_simulator_tests": "passed",
                },
                suite_evidence={
                    "android_connected_emulator_tests": {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 5,
                        "passed_tests": 5,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "evidence_source": f"json_evidence:{dummy_log}",
                        "evidence_log_sha256": dummy_log_sha,
                    },
                    "ios_simulator_tests": {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 7,
                        "passed_tests": 7,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "evidence_source": f"json_evidence:{dummy_log}",
                        "evidence_log_sha256": dummy_log_sha,
                    },
                },
                session_logs={
                    "android_connected_emulator_tests": dummy_log,
                    "ios_simulator_tests": dummy_log,
                },
                git_commit_sha=good_commit,
                expected_commit_sha=good_commit,
                tested_apk_sha256=digests["apk"],
                tested_test_apk_sha256=digests["android_test_apk"],
            )
            self.assertEqual(good_emitted["status"], "passed")
            ver_good = vma.verify_receipt_bound_to_artifacts(
                good_emitted,
                arts,
                expected_commit_sha=good_commit,
                strict_provenance=True,
                session_log_paths={
                    "android_connected_emulator_tests": dummy_log,
                    "ios_simulator_tests": dummy_log,
                },
            )
            self.assertTrue(ver_good["ok"], msg=str(ver_good))
            self.assertTrue(ver_good["full_four_artifact_release_certified"])

            ver_wrong_sha = vma.verify_receipt_bound_to_artifacts(
                good_emitted,
                arts,
                expected_commit_sha="9999999999999999999999999999999999999999",
            )
            self.assertFalse(ver_wrong_sha["ok"])
            self.assertFalse(ver_wrong_sha["full_four_artifact_release_certified"])
            self.assertTrue(any("git_commit_sha_mismatch" in e for e in ver_wrong_sha["errors"]))

            tampered_hmac_rec = json.loads(good_rec_path.read_text(encoding="utf-8"))
            tampered_hmac_rec["executed_tests"] = 99
            ver_tampered_seal = vma.verify_receipt_bound_to_artifacts(tampered_hmac_rec, arts)
            self.assertFalse(ver_tampered_seal["ok"])
            self.assertTrue(any("receipt_integrity_hmac_sha256_mismatch" in e for e in ver_tampered_seal["errors"]))

            missing_skip_rec = json.loads(good_rec_path.read_text(encoding="utf-8"))
            missing_skip_rec.pop("skipped_tests", None)
            vma.seal_receipt_dict(missing_skip_rec)
            ver_missing_skip = vma.verify_receipt_bound_to_artifacts(missing_skip_rec, arts)
            self.assertFalse(ver_missing_skip["ok"])
            self.assertTrue(any("missing_explicit_zero_skipped_tests" in e for e in ver_missing_skip["errors"]))

            # 3. deploy_iphone_x.sh 16.0 regression & store PrivacyInfo.xcprivacy drift regression
            synth_root = base / "synth_repo"
            synth_root.mkdir(parents=True, exist_ok=True)
            _make_synthetic_repo(synth_root, pkg_ios_ver=17)
            (synth_root / "mobile" / "ios" / "deploy_iphone_x.sh").write_text(
                "#!/usr/bin/env bash\nIPHONEOS_DEPLOYMENT_TARGET=16.0\n",
                encoding="utf-8",
            )
            bad_deploy = vma.verify_ios_deployment_targets(synth_root)
            self.assertFalse(bad_deploy["ok"])
            self.assertTrue(any("deploy_iphone_x_sh_target_below_17:16.0" in e for e in bad_deploy["errors"]))

            _make_synthetic_repo(synth_root, pkg_ios_ver=17)
            (synth_root / "mobile" / "store-submission" / "ios" / "PrivacyInfo.xcprivacy").write_text(
                '<?xml version="1.0" encoding="UTF-8"?>\n'
                '<plist version="1.0"><dict>'
                "<key>NSPrivacyTracking</key><false/>"
                "<key>NSPrivacyTrackingDomains</key><array/>"
                "<key>NSPrivacyCollectedDataTypes</key><array/>"
                "<key>NSPrivacyAccessedAPITypes</key><array>"
                "<dict><key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategoryFileTimestamp</string>"
                "<key>NSPrivacyAccessedAPITypeReasons</key><array><string>C617.1</string></array></dict>"
                "</array></dict></plist>\n",
                encoding="utf-8",
            )
            bad_priv = vma.verify_version_alignment(synth_root)
            self.assertFalse(bad_priv["ok"])
            self.assertTrue(
                any("privacy_manifest" in e for e in bad_priv["errors"]),
                msg=str(bad_priv["errors"]),
            )

        # 4. Pure-stdlib structural YAML active-step assertions (`MC-8`, `MC-2`, `MC-6`, Concurrent #19)
        synth_yaml = (
            "name: Synthetic\n"
            "jobs:\n"
            "  gate:\n"
            "    runs-on: ubuntu-24.04\n"
            "    steps:\n"
            "      # - name: Commented Step\n"
            "      #   run: echo fake_gate_token\n"
            "      - name: Disabled If False\n"
            "        if: false\n"
            "        run: echo disabled_gate_token\n"
            "      - name: Disabled Expr False\n"
            "        if: ${{ false }}\n"
            "        run: echo disabled_expr_token\n"
            "      - name: Soft Fail Step\n"
            "        continue-on-error: true\n"
            "        run: echo soft_fail_token\n"
            "      - name: Real Active Gate\n"
            "        run: |\n"
            "          # connectedDebugAndroidTest in comment must be stripped from run_active\n"
            "          adb shell am instrument -w -r\n"
        )
        parsed_synth = vma.parse_github_workflow_active_steps(synth_yaml)
        self.assertEqual(len(parsed_synth["active_steps"]), 1)
        only_active = parsed_synth["active_steps"][0]
        self.assertEqual(only_active["name"], "Real Active Gate")
        self.assertIn("adb shell am instrument -w -r", only_active["run_active"])
        self.assertNotIn("connectedDebugAndroidTest", only_active["run_active"])
        active_blob_synth = "\n".join(st["run_active"] for st in parsed_synth["active_steps"])
        for forbidden_tok in ("fake_gate_token", "disabled_gate_token", "disabled_expr_token", "soft_fail_token"):
            self.assertNotIn(forbidden_tok, active_blob_synth)

        mobile_ci_text = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        parsed_mci = vma.parse_github_workflow_active_steps(mobile_ci_text)
        self.assertTrue(parsed_mci["jobs"])
        for job_id, job_info in parsed_mci["jobs"].items():
            self.assertFalse(job_info["is_disabled_if"], msg=f"Job {job_id} must not have if: false")
            self.assertFalse(job_info["has_continue_on_error"], msg=f"Job {job_id} must not set continue-on-error")
        for st in parsed_mci["all_steps"]:
            self.assertFalse(st["is_disabled_if"], msg=f"Step {st['name']} in {st['job_id']} is disabled")
            self.assertFalse(st["has_continue_on_error"], msg=f"Step {st['name']} in {st['job_id']} sets continue-on-error")

        active_mci_runs = "\n".join(st["run_active"] for st in parsed_mci["active_steps"])
        self.assertNotIn("connectedDebugAndroidTest", active_mci_runs)
        self.assertIn('adb install -r "$STAGED_HOST_APK"', active_mci_runs)
        self.assertIn('adb install -r "$STAGED_HOST_TEST_APK"', active_mci_runs)
        self.assertIn("adb shell am instrument -w -r", active_mci_runs)
        self.assertIn("INST_NUM_TOTAL", active_mci_runs)
        self.assertIn("skipped_tests != 0", active_mci_runs)
        self.assertGreaterEqual(active_mci_runs.count("--strict-provenance"), 7)
        self.assertGreaterEqual(active_mci_runs.count('--expected-commit-sha "${GITHUB_SHA}"'), 7)

        release_yml_text = (REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        parsed_rel = vma.parse_github_workflow_active_steps(release_yml_text)
        for st in parsed_rel["all_steps"]:
            self.assertFalse(st["is_disabled_if"], msg=f"Release step {st['name']} is disabled")
            self.assertFalse(st["has_continue_on_error"], msg=f"Release step {st['name']} sets continue-on-error")
        active_rel_runs = "\n".join(st["run_active"] for st in parsed_rel["active_steps"])
        self.assertNotIn("-ge 126", active_rel_runs)
        self.assertNotIn('get("zero_egress_verified", True)', active_rel_runs)
        self.assertEqual(active_rel_runs.count('if [ "$bench_rc" -ne 0 ]; then'), 2)
        self.assertIn("if ($benchRc -ne 0)", active_rel_runs)
        self.assertEqual(active_rel_runs.count('r.get("zero_egress_verified", False) is True'), 2)
        self.assertIn("$hasZeroEgressVerified", active_rel_runs)

    def test_full_three_stage_mobile_ci_workflow_argument_matrix_deduplicated_receipt(self) -> None:
        """Simulate the full 3-stage `mobile-ci.yml` pipeline using the exact unified-receipt CLI flags from `mobile-ci.yml`."""
        n_swiftpm = 11
        n_sim_unit = 7
        n_sim_ui = 5
        n_sim = n_sim_unit + n_sim_ui
        n_jvm = 17
        n_connected = 3

        expected_git_sha = "4040404040404040404040404040404040404040"
        ci_build_id = "20261219"
        ios_sim_udid = "00008130-0011223344556677"
        emu_serial = "emulator-5554"

        def extract_workflow_verifier_invocations(workflow_text: str, marker_arg: str) -> List[List[str]]:
            lines = workflow_text.splitlines()
            invocations: List[List[str]] = []
            idx = 0
            while idx < len(lines):
                stripped = lines[idx].strip()
                if stripped.startswith("python3 scripts/verify_mobile_artifact_bound_evidence.py"):
                    block_parts: List[str] = []
                    while idx < len(lines):
                        cur = lines[idx].strip()
                        has_cont = cur.endswith("\\")
                        clean_cur = cur[:-1].strip() if has_cont else cur
                        block_parts.append(clean_cur)
                        idx += 1
                        if not has_cont:
                            break
                    joined = " ".join(block_parts)
                    tokens = [
                        (m.group(1) if m.group(1) is not None else m.group(2))
                        for m in re.finditer(r'"([^"]*)"|(\S+)', joined)
                    ]
                    cli_args = tokens[2:]
                    if marker_arg in joined:
                        invocations.append(cli_args)
                    continue
                idx += 1
            return invocations

        workflow_src = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        unified_emit_cmds = extract_workflow_verifier_invocations(
            workflow_src,
            "--emit-receipt build/evidence/mobile_ci_artifact_bound_receipt.json",
        )
        unified_verify_cmds = extract_workflow_verifier_invocations(
            workflow_src,
            "--verify-receipt build/evidence/mobile_ci_artifact_bound_receipt.json",
        )
        self.assertEqual(len(unified_emit_cmds), 1)
        self.assertEqual(len(unified_verify_cmds), 1)

        with tempfile.TemporaryDirectory() as td:
            ws = pathlib.Path(td)
            raw_arts_dir = ws / "raw_arts"
            raw_arts_dir.mkdir(parents=True, exist_ok=True)
            arts = _make_four_artifacts(raw_arts_dir)

            # Stage 1 (`ios-xcframework` job): TWO distinct logs -> combined top-level session_log_sha256 in ios_xcframework_receipt.json
            ios_build = ws / "build"
            ios_build.mkdir(parents=True, exist_ok=True)
            xcfw_dir = ios_build / "SelfwareCore.xcframework"
            (xcfw_dir / "ios-arm64" / "Headers").mkdir(parents=True, exist_ok=True)
            (xcfw_dir / "Info.plist").write_text(
                (arts["xcframework"] / "Info.plist").read_text(encoding="utf-8"),
                encoding="utf-8",
            )
            (xcfw_dir / "ios-arm64" / "libselfware_mobile.a").write_bytes(
                (arts["xcframework"] / "ios-arm64" / "libselfware_mobile.a").read_bytes()
            )
            (xcfw_dir / "ios-arm64" / "Headers" / "selfware_mobile.h").write_text(
                (arts["xcframework"] / "ios-arm64" / "Headers" / "selfware_mobile.h").read_text(encoding="utf-8"),
                encoding="utf-8",
            )
            xcfw_sha = vma.compute_artifact_sha256(xcfw_dir)

            swiftpm_log = ios_build / "ios_swiftpm_test.log"
            swiftpm_log.write_text(
                "Test Suite 'All tests' passed\n"
                + f"Executed {n_swiftpm} tests, with 0 failures (0 unexpected) in 0.31s"
                + "\n",
                encoding="utf-8",
            )
            xcodebuild_log = ios_build / "ios_xcodebuild_test.log"
            xcodebuild_log.write_text(
                "Test Suite 'SelfwareSubstrateTests.xctest' passed\n"
                + f"    Executed {n_sim_unit} tests, with 0 failures (0 unexpected) in 0.52s"
                + "\n"
                + "Test Suite 'SelfwareSubstrateUITests.xctest' passed\n"
                + f"    Executed {n_sim_ui} tests, with 0 failures (0 unexpected) in 1.14s"
                + "\n",
                encoding="utf-8",
            )
            swiftpm_log_sha = hashlib.sha256(swiftpm_log.read_bytes()).hexdigest()
            xcodebuild_log_sha = hashlib.sha256(xcodebuild_log.read_bytes()).hexdigest()
            self.assertNotEqual(swiftpm_log_sha, xcodebuild_log_sha)

            (ios_build / "ios_swiftpm_test_evidence.json").write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "git_commit_sha": expected_git_sha,
                        "session_id": f"gha-{ci_build_id}-ios-swiftpm",
                        "build_id": ci_build_id,
                        "session_log_path": "build/ios_swiftpm_test.log",
                        "session_log_sha256": swiftpm_log_sha,
                        "log_sha256": swiftpm_log_sha,
                        "executed_tests": n_swiftpm,
                        "passed_tests": n_swiftpm,
                        "failed_tests": 0,
                        "failures": 0,
                        "errors": 0,
                        "skipped_tests": 0,
                    },
                    indent=2,
                )
                + "\n",
                encoding="utf-8",
            )
            (ios_build / "ios_validation_evidence.json").write_text(
                json.dumps(
                    {
                        "status": "passed",
                        "verified": True,
                        "git_sha": expected_git_sha,
                        "git_commit_sha": expected_git_sha,
                        "session_id": f"gha-{ci_build_id}-ios-sim-{ios_sim_udid}",
                        "build_id": ci_build_id,
                        "simulator_udid": ios_sim_udid,
                        "session_log_path": "build/ios_xcodebuild_test.log",
                        "session_log_sha256": xcodebuild_log_sha,
                        "log_sha256": xcodebuild_log_sha,
                        "executed_tests": n_sim,
                        "passed_tests": n_sim,
                        "failed_tests": 0,
                        "failures": 0,
                        "errors": 0,
                        "skipped_tests": 0,
                        "xctest_counts": {
                            "SelfwareSubstrateTests.xctest": n_sim_unit,
                            "SelfwareSubstrateUITests.xctest": n_sim_ui,
                        },
                        "artifacts": {"xcframework": {"sha256": xcfw_sha}},
                    },
                    indent=2,
                )
                + "\n",
                encoding="utf-8",
            )

            prev_cwd = os.getcwd()
            prev_gha_sha = os.environ.get("GITHUB_SHA")
            os.environ["GITHUB_SHA"] = expected_git_sha
            os.chdir(ws)
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    rc_ios_emit = vma.main(
                        [
                            "--emit-receipt",
                            "build/ios_xcframework_receipt.json",
                            "--require-release-grade-evidence",
                            "--strict-provenance",
                            "--expected-commit-sha",
                            expected_git_sha,
                            "--session-id",
                            f"gha-{ci_build_id}-ios-{ios_sim_udid}",
                            "--build-id",
                            ci_build_id,
                            "--simulator-udid",
                            ios_sim_udid,
                            "--session-log",
                            "ios_swiftpm_tests=build/ios_swiftpm_test.log",
                            "--session-log",
                            "ios_simulator_tests=build/ios_xcodebuild_test.log",
                            "--artifact",
                            "xcframework=build/SelfwareCore.xcframework",
                            "--expected-artifact-sha256",
                            f"xcframework={xcfw_sha}",
                            "--derive-outcomes-from-json",
                            "ios_swiftpm_tests=build/ios_swiftpm_test_evidence.json",
                            "--derive-outcomes-from-json",
                            "ios_simulator_tests=build/ios_validation_evidence.json",
                        ]
                    )
                    rc_ios_verify = vma.main(
                        [
                            "--verify-receipt",
                            "build/ios_xcframework_receipt.json",
                            "--require-release-grade-evidence",
                            "--strict-provenance",
                            "--expected-commit-sha",
                            expected_git_sha,
                            "--session-log",
                            "ios_swiftpm_tests=build/ios_swiftpm_test.log",
                            "--session-log",
                            "ios_simulator_tests=build/ios_xcodebuild_test.log",
                            "--required-artifacts",
                            "xcframework",
                            "--artifact",
                            "xcframework=build/SelfwareCore.xcframework",
                            "--expected-artifact-sha256",
                            f"xcframework={xcfw_sha}",
                        ]
                    )
                self.assertEqual(rc_ios_emit, 0)
                self.assertEqual(rc_ios_verify, 0)
                ios_rec_obj = json.loads((ios_build / "ios_xcframework_receipt.json").read_text(encoding="utf-8"))
                self.assertEqual(ios_rec_obj["executed_tests"], n_swiftpm + n_sim)
                self.assertNotEqual(ios_rec_obj["session_log_sha256"], swiftpm_log_sha)
                self.assertNotEqual(ios_rec_obj["session_log_sha256"], xcodebuild_log_sha)

                # Stage iOS artifacts into `staged-ios/build/...` exactly like `actions/download-artifact`
                staged_ios_build = ws / "staged-ios" / "build"
                staged_ios_build.mkdir(parents=True, exist_ok=True)
                for fname in (
                    "ios_xcframework_receipt.json",
                    "ios_swiftpm_test_evidence.json",
                    "ios_validation_evidence.json",
                    "ios_swiftpm_test.log",
                    "ios_xcodebuild_test.log",
                ):
                    (staged_ios_build / fname).write_bytes((ios_build / fname).read_bytes())
                staged_xcfw = staged_ios_build / "SelfwareCore.xcframework"
                (staged_xcfw / "ios-arm64" / "Headers").mkdir(parents=True, exist_ok=True)
                (staged_xcfw / "Info.plist").write_bytes((xcfw_dir / "Info.plist").read_bytes())
                (staged_xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(
                    (xcfw_dir / "ios-arm64" / "libselfware_mobile.a").read_bytes()
                )
                (staged_xcfw / "ios-arm64" / "Headers" / "selfware_mobile.h").write_bytes(
                    (xcfw_dir / "ios-arm64" / "Headers" / "selfware_mobile.h").read_bytes()
                )

                # Stage 2 (`android-arm64-aar` job + `--parse-am-instrument-log`)
                (ws / "selfware-substrate-arm64-debug.apk").write_bytes(arts["apk"].read_bytes())
                (ws / "selfware-substrate-arm64-debug-androidTest.apk").write_bytes(
                    arts["android_test_apk"].read_bytes()
                )
                apk_sha = vma.compute_artifact_sha256(ws / "selfware-substrate-arm64-debug.apk")
                test_apk_sha = vma.compute_artifact_sha256(ws / "selfware-substrate-arm64-debug-androidTest.apk")
                (ws / "android_jvm_unit_test.log").write_text(
                    "> Task :app:testDebugUnitTest\n"
                    + f"BUILD SUCCESSFUL ({n_jvm} tests passed)"
                    + "\n",
                    encoding="utf-8",
                )
                jvm_junit_dir = (
                    ws
                    / "mobile"
                    / "android"
                    / "SelfwareSubstrate"
                    / "app"
                    / "build"
                    / "test-results"
                    / "testDebugUnitTest"
                )
                jvm_junit_dir.mkdir(parents=True, exist_ok=True)
                jvm_cases = "".join(
                    f'<testcase classname="design.selfware.substrate.JvmUnitTest" name="t{i}" time="0.01"/>'
                    for i in range(n_jvm)
                )
                (jvm_junit_dir / "TEST-design.selfware.substrate.JvmUnitTest.xml").write_text(
                    f'<testsuite name="design.selfware.substrate.JvmUnitTest" tests="{n_jvm}" failures="0" errors="0" skipped="0">'
                    + jvm_cases
                    + "</testsuite>\n",
                    encoding="utf-8",
                )
                (ws / "android_apk_sha256_manifest.json").write_text(
                    json.dumps(
                        {
                            "status": "passed",
                            "verified": True,
                            "artifacts": {
                                "apk": {"sha256": apk_sha},
                                "android_test_apk": {"sha256": test_apk_sha},
                            },
                        },
                        indent=2,
                    )
                    + "\n",
                    encoding="utf-8",
                )

                with contextlib.redirect_stdout(io.StringIO()):
                    rc_apk_emit = vma.main(
                        [
                            "--emit-receipt",
                            "android_apk_build_receipt.json",
                            "--require-release-grade-evidence",
                            "--strict-provenance",
                            "--expected-commit-sha",
                            expected_git_sha,
                            "--session-id",
                            f"gha-{ci_build_id}-android-jvm-build",
                            "--build-id",
                            ci_build_id,
                            "--session-log",
                            "android_jvm_unit_tests=android_jvm_unit_test.log",
                            "--artifact",
                            "apk=selfware-substrate-arm64-debug.apk",
                            "--artifact",
                            "android_test_apk=selfware-substrate-arm64-debug-androidTest.apk",
                            "--expected-artifact-sha256",
                            f"apk={apk_sha}",
                            "--expected-artifact-sha256",
                            f"android_test_apk={test_apk_sha}",
                            "--derive-outcomes-from-junit",
                            "android_jvm_unit_tests=mobile/android/SelfwareSubstrate/app/build/test-results/testDebugUnitTest",
                        ]
                    )
                    rc_apk_verify = vma.main(
                        [
                            "--verify-receipt",
                            "android_apk_build_receipt.json",
                            "--require-release-grade-evidence",
                            "--strict-provenance",
                            "--expected-commit-sha",
                            expected_git_sha,
                            "--session-log",
                            "android_jvm_unit_tests=android_jvm_unit_test.log",
                            "--required-artifacts",
                            "apk,android_test_apk",
                            "--artifact",
                            "apk=selfware-substrate-arm64-debug.apk",
                            "--artifact",
                            "android_test_apk=selfware-substrate-arm64-debug-androidTest.apk",
                            "--expected-artifact-sha256",
                            f"apk={apk_sha}",
                            "--expected-artifact-sha256",
                            f"android_test_apk={test_apk_sha}",
                        ]
                    )
                self.assertEqual(rc_apk_emit, 0)
                self.assertEqual(rc_apk_verify, 0)

                staged_android = ws / "staged-android-apk"
                staged_android.mkdir(parents=True, exist_ok=True)
                for fname in (
                    "selfware-substrate-arm64-debug.apk",
                    "selfware-substrate-arm64-debug-androidTest.apk",
                    "android_apk_build_receipt.json",
                    "android_apk_sha256_manifest.json",
                    "android_jvm_unit_test.log",
                ):
                    (staged_android / fname).write_bytes((ws / fname).read_bytes())

                ev_dir = ws / "build" / "evidence"
                ev_dir.mkdir(parents=True, exist_ok=True)
                repo_contracts_buf = io.StringIO()
                with contextlib.redirect_stdout(repo_contracts_buf):
                    rc_contracts = vma.main(
                        [
                            "--repo-root",
                            str(REPO_ROOT),
                            "--check-repo-contracts",
                            "--require-package-swift-ios17",
                        ]
                    )
                self.assertEqual(rc_contracts, 0)
                (ev_dir / "repo_contracts_evidence.json").write_text(
                    repo_contracts_buf.getvalue(),
                    encoding="utf-8",
                )

                for snap_name in ("on_device_pre_test_sha256.json", "on_device_post_test_sha256.json"):
                    (ev_dir / snap_name).write_text(
                        json.dumps(
                            {
                                "device_serial": emu_serial,
                                "installed_device_apk_sha256": apk_sha,
                                "installed_device_test_apk_sha256": test_apk_sha,
                            },
                            indent=2,
                        )
                        + "\n",
                        encoding="utf-8",
                    )

                inst_lines: List[str] = []
                for idx_c in range(1, n_connected + 1):
                    for code in (1, 0):
                        inst_lines.extend(
                            [
                                "INSTRUMENTATION_STATUS: class=design.selfware.substrate.ConnectedSuite",
                                f"INSTRUMENTATION_STATUS: current={idx_c}",
                                f"INSTRUMENTATION_STATUS: numtests={n_connected}",
                                f"INSTRUMENTATION_STATUS: test=connectedCase{idx_c}",
                                f"INSTRUMENTATION_STATUS_CODE: {code}",
                            ]
                        )
                inst_lines.extend(
                    [
                        "INSTRUMENTATION_RESULT: stream=",
                        "Time: 1.25",
                        "",
                        f"OK ({n_connected} tests)",
                        "",
                        "INSTRUMENTATION_CODE: -1",
                        "",
                    ]
                )
                (ev_dir / "android_emulator_instrument.log").write_text("\n".join(inst_lines), encoding="utf-8")

                with contextlib.redirect_stdout(io.StringIO()):
                    rc_parse_inst = vma.main(
                        [
                            "--parse-am-instrument-log",
                            "build/evidence/android_emulator_instrument.log",
                            "--strict-provenance",
                            "--expected-commit-sha",
                            expected_git_sha,
                            "--session-id",
                            f"gha-{ci_build_id}-android-{emu_serial}",
                            "--build-id",
                            ci_build_id,
                            "--device-serial",
                            emu_serial,
                            "--write-instrument-junit-xml",
                            "build/evidence/connected-junit/TEST-installed-artifact-androidTest.xml",
                            "--write-connected-evidence-json",
                            "build/evidence/android_connected_test_evidence.json",
                            "--upstream-apk-manifest",
                            "staged-android-apk/android_apk_sha256_manifest.json",
                            "--pre-test-device-sha256",
                            "build/evidence/on_device_pre_test_sha256.json",
                            "--post-test-device-sha256",
                            "build/evidence/on_device_post_test_sha256.json",
                            "--artifact",
                            "apk=staged-android-apk/selfware-substrate-arm64-debug.apk",
                            "--artifact",
                            "android_test_apk=staged-android-apk/selfware-substrate-arm64-debug-androidTest.apk",
                            "--expected-artifact-sha256",
                            f"apk={apk_sha}",
                            "--expected-artifact-sha256",
                            f"android_test_apk={test_apk_sha}",
                        ]
                    )
                self.assertEqual(rc_parse_inst, 0)

                # Stage 3 (`android-connected-emulator-evidence` unified receipt):
                # Substitute exact env variables into the live flags parsed from `.github/workflows/mobile-ci.yml`.
                substitutions = {
                    "${GITHUB_SHA}": expected_git_sha,
                    "${CI_BUILD_ID}": ci_build_id,
                    "${EMU_SERIAL}": emu_serial,
                    "${EXPECTED_APK_SHA256}": apk_sha,
                    "${EXPECTED_TEST_APK_SHA256}": test_apk_sha,
                    "${EXPECTED_XCFW_SHA256}": xcfw_sha,
                    "${INSTALLED_DEVICE_APK_SHA256}": apk_sha,
                    "${INSTALLED_DEVICE_TEST_APK_SHA256}": test_apk_sha,
                }

                def expand_vars(raw_args: List[str]) -> List[str]:
                    expanded: List[str] = []
                    for arg in raw_args:
                        out_arg = arg
                        for var_k, var_v in substitutions.items():
                            out_arg = out_arg.replace(var_k, var_v)
                        self.assertNotIn("${", out_arg, msg=f"Unexpanded workflow variable in {out_arg}")
                        expanded.append(out_arg)
                    return expanded

                emit_argv = expand_vars(unified_emit_cmds[0])
                verify_argv = expand_vars(unified_verify_cmds[0])

                # Negative regression control: re-adding the old colliding aggregate iOS receipt + single xcodebuild log MUST fail closed!
                buggy_out = io.StringIO()
                with contextlib.redirect_stdout(buggy_out):
                    rc_buggy = vma.main(
                        emit_argv
                        + [
                            "--session-log",
                            "ios_swiftpm_and_simulator_tests=staged-ios/build/ios_xcodebuild_test.log",
                            "--derive-outcomes-from-json",
                            "ios_swiftpm_and_simulator_tests=staged-ios/build/ios_xcframework_receipt.json",
                        ]
                    )
                self.assertEqual(rc_buggy, 1)
                self.assertIn(
                    "suite_session_log_sha256_mismatch_ios_swiftpm_and_simulator_tests",
                    json.loads(buggy_out.getvalue()).get("emit_error", ""),
                )

                emit_stdout = io.StringIO()
                with contextlib.redirect_stdout(emit_stdout):
                    rc_unified_emit = vma.main(emit_argv)
                self.assertEqual(rc_unified_emit, 0, msg=emit_stdout.getvalue())
                emit_report = json.loads(emit_stdout.getvalue())
                self.assertTrue(emit_report["ok"])

                verify_stdout = io.StringIO()
                with contextlib.redirect_stdout(verify_stdout):
                    rc_unified_verify = vma.main(verify_argv)
                self.assertEqual(rc_unified_verify, 0, msg=verify_stdout.getvalue())
                verify_report = json.loads(verify_stdout.getvalue())
                self.assertTrue(verify_report["ok"])
                self.assertTrue(verify_report["receipt_verification"]["ok"])

                unified_receipt = json.loads(
                    (ev_dir / "mobile_ci_artifact_bound_receipt.json").read_text(encoding="utf-8")
                )
                self.assertEqual(unified_receipt["status"], "passed")
                self.assertTrue(unified_receipt["verified"])
                self.assertEqual(unified_receipt["tested_apk_sha256"], apk_sha)
                self.assertEqual(unified_receipt["tested_test_apk_sha256"], test_apk_sha)
                self.assertEqual(
                    unified_receipt["suite_evidence"]["android_connected_emulator_tests"]["tested_apk_sha256"],
                    apk_sha,
                )

                suite_ev = unified_receipt["suite_evidence"]
                self.assertEqual(
                    set(suite_ev.keys()),
                    {
                        "repo_abi_and_version_contracts",
                        "ios_swiftpm_tests",
                        "ios_simulator_tests",
                        "android_jvm_unit_tests",
                        "android_connected_emulator_tests",
                    },
                )
                self.assertEqual(suite_ev["ios_swiftpm_tests"]["executed_tests"], n_swiftpm)
                self.assertEqual(suite_ev["ios_simulator_tests"]["executed_tests"], n_sim)
                self.assertEqual(suite_ev["android_jvm_unit_tests"]["executed_tests"], n_jvm)
                self.assertEqual(suite_ev["android_connected_emulator_tests"]["executed_tests"], n_connected)

                total_executed_tests = sum(
                    suite_ev[s]["executed_tests"]
                    for s in (
                        "ios_swiftpm_tests",
                        "ios_simulator_tests",
                        "android_jvm_unit_tests",
                        "android_connected_emulator_tests",
                    )
                )
                self.assertEqual(
                    total_executed_tests,
                    n_swiftpm + n_sim + n_jvm + n_connected,
                )
                n_repo_contracts = suite_ev["repo_abi_and_version_contracts"]["executed_tests"]
                self.assertEqual(
                    unified_receipt["executed_tests"],
                    total_executed_tests + n_repo_contracts,
                )
            finally:
                os.chdir(prev_cwd)
                if prev_gha_sha is None:
                    os.environ.pop("GITHUB_SHA", None)
                else:
                    os.environ["GITHUB_SHA"] = prev_gha_sha

    def test_apk_signing_block_v2_and_v3_reject_empty_signature_lists_fail_closed(self) -> None:
        """B-P2-23 (`MC-5`): Reject APK v2/v3 signing blocks with empty `signatures` lists or 0-byte `sig_bytes`."""
        expected_cert_sha = hashlib.sha256(SYNTHETIC_APK_CERT_DER).hexdigest()
        with tempfile.TemporaryDirectory() as td:
            base = pathlib.Path(td)
            valid_v2 = base / "valid_v2.apk"
            valid_v2.write_bytes(
                _build_synthetic_signed_apk_bytes(
                    SYNTHETIC_APK_CERT_DER,
                    b"valid-v2",
                    scheme_id=0x7109871A,
                    include_signature=True,
                )
            )
            self.assertEqual(vma.extract_apk_signing_cert_sha256(valid_v2), expected_cert_sha)

            valid_v3 = base / "valid_v3.apk"
            valid_v3.write_bytes(
                _build_synthetic_signed_apk_bytes(
                    SYNTHETIC_APK_CERT_DER,
                    b"valid-v3",
                    scheme_id=0xF05368C0,
                    include_signature=True,
                )
            )
            self.assertEqual(vma.extract_apk_signing_cert_sha256(valid_v3), expected_cert_sha)

            empty_sigs_v2 = base / "empty_sigs_v2.apk"
            empty_sigs_v2.write_bytes(
                _build_synthetic_signed_apk_bytes(
                    SYNTHETIC_APK_CERT_DER,
                    b"empty-v2",
                    scheme_id=0x7109871A,
                    include_signature=False,
                )
            )
            with self.assertRaises(ValueError) as ctx_v2:
                vma.extract_apk_signing_cert_sha256(empty_sigs_v2)
            self.assertIn("apk_signing_block_empty_signatures", str(ctx_v2.exception))

            empty_sigs_v3 = base / "empty_sigs_v3.apk"
            empty_sigs_v3.write_bytes(
                _build_synthetic_signed_apk_bytes(
                    SYNTHETIC_APK_CERT_DER,
                    b"empty-v3",
                    scheme_id=0xF05368C0,
                    include_signature=False,
                )
            )
            with self.assertRaises(ValueError) as ctx_v3:
                vma.extract_apk_signing_cert_sha256(empty_sigs_v3)
            self.assertIn("apk_signing_block_empty_signatures", str(ctx_v3.exception))

            zero_len_sig_bytes = base / "zero_sig_bytes_v2.apk"
            zero_len_sig_bytes.write_bytes(
                _build_synthetic_signed_apk_bytes(
                    SYNTHETIC_APK_CERT_DER,
                    b"zero-sig-bytes",
                    scheme_id=0x7109871A,
                    include_signature=True,
                    sig_bytes=b"",
                )
            )
            with self.assertRaises(ValueError) as ctx_zero_bytes:
                vma.extract_apk_signing_cert_sha256(zero_len_sig_bytes)
            self.assertIn("apk_signing_block_empty_signatures", str(ctx_zero_bytes.exception))

            # Dual v3 (valid) + v2 (empty signatures) MUST also fail closed (`Rule 5` sweep)
            forged_v2_signer = _u32_prefixed(
                _u32_prefixed(
                    _u32_prefixed(_u32_prefixed(struct.pack("<I", 0x0103) + _u32_prefixed(b"\xbb" * 32)))
                    + _u32_prefixed(_u32_prefixed(SYNTHETIC_APK_CERT_DER))
                    + _u32_prefixed(b"")
                )
                + _u32_prefixed(b"")
                + _u32_prefixed(b"pubkey")
            )
            forged_v2_pair_body = struct.pack("<I", 0x7109871A) + _u32_prefixed(forged_v2_signer)
            forged_v2_pair = struct.pack("<Q", len(forged_v2_pair_body)) + forged_v2_pair_body
            hybrid_v3_valid_v2_empty = base / "hybrid_v3_valid_v2_empty.apk"
            hybrid_v3_valid_v2_empty.write_bytes(
                _build_synthetic_signed_apk_bytes(
                    SYNTHETIC_APK_CERT_DER,
                    b"hybrid",
                    scheme_id=0xF05368C0,
                    include_signature=True,
                    extra_scheme_pair=forged_v2_pair,
                )
            )
            with self.assertRaises(ValueError) as ctx_hybrid:
                vma.extract_apk_signing_cert_sha256(hybrid_v3_valid_v2_empty)
            self.assertIn("apk_signing_block_empty_signatures", str(ctx_hybrid.exception))

            # End-to-end emit_artifact_bound_receipt & verify_receipt_bound_to_artifacts fail-closed gates
            arts = _make_four_artifacts(base / "arts")
            dummy_log = base / "connected.log"
            dummy_log.write_text("OK (4 tests)\n", encoding="utf-8")
            dummy_log_sha = vma.measure_session_log_sha256(dummy_log)
            commit_sha = "abcdef0123456789abcdef0123456789abcdef01"
            good_rec_path = base / "good_rec.json"
            good_rec = vma.emit_artifact_bound_receipt(
                good_rec_path,
                arts,
                {
                    "android_connected_emulator_tests": "passed",
                    "ios_simulator_tests": "passed",
                },
                suite_evidence={
                    "android_connected_emulator_tests": {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 4,
                        "passed_tests": 4,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "evidence_source": f"json_evidence:{dummy_log}",
                        "evidence_log_sha256": dummy_log_sha,
                    },
                    "ios_simulator_tests": {
                        "status": "passed",
                        "verified": True,
                        "executed_tests": 3,
                        "passed_tests": 3,
                        "failed_tests": 0,
                        "error_tests": 0,
                        "skipped_tests": 0,
                        "evidence_source": f"json_evidence:{dummy_log}",
                        "evidence_log_sha256": dummy_log_sha,
                    },
                },
                session_logs={
                    "android_connected_emulator_tests": dummy_log,
                    "ios_simulator_tests": dummy_log,
                },
                git_commit_sha=commit_sha,
                tested_apk_sha256=vma.compute_artifact_sha256(arts["apk"]),
            )
            self.assertEqual(
                good_rec["artifacts"]["apk"]["signing_cert_sha256"],
                expected_cert_sha,
            )

            bad_arts = dict(arts)
            bad_arts["apk"] = empty_sigs_v2
            with self.assertRaises(ValueError) as ctx_emit_empty:
                vma.emit_artifact_bound_receipt(
                    base / "bad_rec.json",
                    bad_arts,
                    {
                        "android_connected_emulator_tests": "passed",
                        "ios_simulator_tests": "passed",
                    },
                    suite_evidence={
                        "android_connected_emulator_tests": {
                            "status": "passed",
                            "verified": True,
                            "executed_tests": 4,
                            "passed_tests": 4,
                            "failed_tests": 0,
                            "error_tests": 0,
                            "skipped_tests": 0,
                            "evidence_source": f"json_evidence:{dummy_log}",
                            "evidence_log_sha256": dummy_log_sha,
                        },
                        "ios_simulator_tests": {
                            "status": "passed",
                            "verified": True,
                            "executed_tests": 3,
                            "passed_tests": 3,
                            "failed_tests": 0,
                            "error_tests": 0,
                            "skipped_tests": 0,
                            "evidence_source": f"json_evidence:{dummy_log}",
                            "evidence_log_sha256": dummy_log_sha,
                        },
                    },
                    git_commit_sha=commit_sha,
                )
            self.assertIn("apk_signing_block_empty_signatures", str(ctx_emit_empty.exception))

            ver_bad_apk = vma.verify_receipt_bound_to_artifacts(good_rec, bad_arts)
            self.assertFalse(ver_bad_apk["ok"])
            self.assertTrue(
                any("apk_signing_block_empty_signatures" in err for err in ver_bad_apk["errors"]),
                msg=str(ver_bad_apk["errors"]),
            )

            # Release signing gate (`SELFWARE_REQUIRE_RELEASE_SIGNING=1` vs PR debug `"0"`)
            unsigned_apk = base / "unsigned_debug.apk"
            with zipfile.ZipFile(unsigned_apk, "w") as uzf:
                uzf.writestr("AndroidManifest.xml", "<manifest/>")
            self.assertIsNone(vma.extract_apk_signing_cert_sha256(unsigned_apk))
            unsigned_arts = dict(arts)
            unsigned_arts["apk"] = unsigned_apk
            with self.assertRaises(ValueError) as ctx_rel_sig:
                vma.emit_artifact_bound_receipt(
                    base / "unsigned_rel.json",
                    unsigned_arts,
                    {"android_jvm_unit_tests": "passed"},
                    suite_evidence={
                        "android_jvm_unit_tests": {
                            "status": "passed",
                            "verified": True,
                            "executed_tests": 2,
                            "passed_tests": 2,
                            "failed_tests": 0,
                            "error_tests": 0,
                            "skipped_tests": 0,
                            "evidence_source": f"junit_xml:{dummy_log}",
                            "evidence_log_sha256": dummy_log_sha,
                        }
                    },
                    git_commit_sha=commit_sha,
                    require_release_signing=True,
                )
            self.assertIn("missing_release_apk_signing_certificate:apk", str(ctx_rel_sig.exception))

    def test_strict_provenance_requires_non_tautological_on_device_tested_apk_sha256(self) -> None:
        """B-P2-21 (`MC-2`): `--strict-provenance` rejects missing or mismatched `tested_apk_sha256` without tautological fallback."""
        with tempfile.TemporaryDirectory() as td:
            base = pathlib.Path(td)
            arts = _make_four_artifacts(base)
            apk_sha = vma.compute_artifact_sha256(arts["apk"])
            test_apk_sha = vma.compute_artifact_sha256(arts["android_test_apk"])
            log_file = base / "inst.log"
            log_file.write_text("OK (12 tests)\n", encoding="utf-8")
            log_sha = vma.measure_session_log_sha256(log_file)
            commit_sha = "1234567890abcdef1234567890abcdef12345678"

            suite_ev = {
                "android_connected_emulator_tests": {
                    "status": "passed",
                    "verified": True,
                    "executed_tests": 12,
                    "passed_tests": 12,
                    "failed_tests": 0,
                    "error_tests": 0,
                    "skipped_tests": 0,
                    "evidence_source": f"json_evidence:{log_file}",
                    "evidence_log_sha256": log_sha,
                },
                "ios_simulator_tests": {
                    "status": "passed",
                    "verified": True,
                    "executed_tests": 6,
                    "passed_tests": 6,
                    "failed_tests": 0,
                    "error_tests": 0,
                    "skipped_tests": 0,
                    "evidence_source": f"json_evidence:{log_file}",
                    "evidence_log_sha256": log_sha,
                },
            }
            sess_logs = {
                "android_connected_emulator_tests": log_file,
                "ios_simulator_tests": log_file,
            }

            # 1. Emitting in strict_provenance WITHOUT tested_apk_sha256 MUST fail closed
            with self.assertRaises(ValueError) as ctx_missing_emit:
                vma.emit_artifact_bound_receipt(
                    base / "missing_tested_strict.json",
                    arts,
                    {
                        "android_connected_emulator_tests": "passed",
                        "ios_simulator_tests": "passed",
                    },
                    suite_evidence=suite_ev,
                    session_logs=sess_logs,
                    git_commit_sha=commit_sha,
                    expected_commit_sha=commit_sha,
                    strict_provenance=True,
                )
            self.assertIn("strict_provenance_missing_tested_apk_sha256", str(ctx_missing_emit.exception))

            # 2. Emitting without strict_provenance does NOT tautologically populate `tested_apk_sha256`
            non_strict_rec = vma.emit_artifact_bound_receipt(
                base / "non_strict.json",
                arts,
                {
                    "android_connected_emulator_tests": "passed",
                    "ios_simulator_tests": "passed",
                },
                suite_evidence=suite_ev,
                session_logs=sess_logs,
                git_commit_sha=commit_sha,
                strict_provenance=False,
            )
            self.assertNotIn("tested_apk_sha256", non_strict_rec)

            # Verifying that receipt under strict_provenance=True MUST reject missing `tested_apk_sha256`
            ver_missing_strict = vma.verify_receipt_bound_to_artifacts(
                non_strict_rec,
                arts,
                expected_commit_sha=commit_sha,
                strict_provenance=True,
                session_log_paths=sess_logs,
            )
            self.assertFalse(ver_missing_strict["ok"])
            self.assertEqual(ver_missing_strict["decision"], vma.DECISION_BLOCKED_MISSING_DIGEST)
            self.assertIn("strict_provenance_missing_tested_apk_sha256", ver_missing_strict["errors"])

            # 3. Mismatched on-device tested_apk_sha256 MUST fail closed
            wrong_device_sha = "f" * 64
            with self.assertRaises(ValueError) as ctx_mismatch_emit:
                vma.emit_artifact_bound_receipt(
                    base / "mismatch_tested.json",
                    arts,
                    {
                        "android_connected_emulator_tests": "passed",
                        "ios_simulator_tests": "passed",
                    },
                    suite_evidence=suite_ev,
                    session_logs=sess_logs,
                    git_commit_sha=commit_sha,
                    expected_commit_sha=commit_sha,
                    strict_provenance=True,
                    tested_apk_sha256=wrong_device_sha,
                )
            self.assertIn("tested_apk_sha256_mismatch", str(ctx_mismatch_emit.exception))

            # 4. Matching explicit on-device tested_apk_sha256 + tested_test_apk_sha256 succeeds
            strict_ok_rec = vma.emit_artifact_bound_receipt(
                base / "strict_ok.json",
                arts,
                {
                    "android_connected_emulator_tests": "passed",
                    "ios_simulator_tests": "passed",
                },
                suite_evidence=suite_ev,
                session_logs=sess_logs,
                git_commit_sha=commit_sha,
                expected_commit_sha=commit_sha,
                strict_provenance=True,
                tested_apk_sha256=apk_sha,
                tested_test_apk_sha256=test_apk_sha,
            )
            self.assertEqual(strict_ok_rec["tested_apk_sha256"], apk_sha)
            self.assertEqual(strict_ok_rec["tested_test_apk_sha256"], test_apk_sha)
            ver_strict_ok = vma.verify_receipt_bound_to_artifacts(
                strict_ok_rec,
                arts,
                expected_commit_sha=commit_sha,
                strict_provenance=True,
                session_log_paths=sess_logs,
                tested_apk_sha256=apk_sha,
                tested_test_apk_sha256=test_apk_sha,
            )
            self.assertTrue(ver_strict_ok["ok"], msg=str(ver_strict_ok))

    def test_cli_apk_and_test_apk_pair_contract_and_mobile_ci_full_package_gate(self) -> None:
        """B-P2-21 & B-P2-23: Verify `--apk` + `--test-apk` pair contract and full headless package execution in `mobile-ci.yml`."""
        help_text = vma.build_arg_parser().format_help()
        collapsed_help = re.sub(r"-\s+", "-", " ".join(help_text.split()))
        self.assertIn("--apk", collapsed_help)
        self.assertIn("--test-apk", collapsed_help)
        self.assertIn("requires --test-apk", collapsed_help)

        out_only_apk = io.StringIO()
        with contextlib.redirect_stdout(out_only_apk):
            rc_only_apk = vma.main(["--verify-receipt", "nonexistent.json", "--apk", "only_app.apk"])
        self.assertEqual(rc_only_apk, 1)
        self.assertIn(
            "apk_and_test_apk_must_be_supplied_as_a_pair",
            json.loads(out_only_apk.getvalue()).get("error", ""),
        )

        out_only_tapk = io.StringIO()
        with contextlib.redirect_stdout(out_only_tapk):
            rc_only_tapk = vma.main(["--verify-receipt", "nonexistent.json", "--test-apk", "only_test.apk"])
        self.assertEqual(rc_only_tapk, 1)
        self.assertIn(
            "apk_and_test_apk_must_be_supplied_as_a_pair",
            json.loads(out_only_tapk.getvalue()).get("error", ""),
        )

        ci_yml = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        # Release signing must be gated strictly on `refs/tags/` (never unconditional `"1"` on PR debug runs)
        self.assertIn(
            "SELFWARE_REQUIRE_RELEASE_SIGNING: ${{ startsWith(github.ref, 'refs/tags/') && '1' || '0' }}",
            ci_yml,
        )
        self.assertNotIn('SELFWARE_REQUIRE_RELEASE_SIGNING: "1"', ci_yml)

        # Full headless instrumented package execution instead of legacy 3-class `-e class` restriction
        self.assertIn("-e package design.selfware.substrate", ci_yml)
        self.assertIn('-e notClass "${HEADLESS_EXCLUDED_TEST_CLASSES}"', ci_yml)
        self.assertNotIn(
            "-e class design.selfware.substrate.NativeSubstrateLaunchInstrumentedTest,design.selfware.substrate.PqIdentityInstrumentedTest,design.selfware.substrate.HardwareProbeInstrumentedTest",
            ci_yml,
        )
        # Verify all 14 headless-compatible instrumented suites remain unexcluded
        for required_headless_suite in (
            "NativeSubstrateLaunchInstrumentedTest",
            "PqIdentityInstrumentedTest",
            "HardwareProbeInstrumentedTest",
            "SelfwareNeuralBenchmarkTest",
            "WorkspaceAndCompatibilityInstrumentedTest",
            "ResponsiveViewportComposeTest",
            "LiveUiSculptorComposeAuditTest",
            "VisualGuidelineAuditComposeTest",
            "ScreenSizeAndPermissionsInstrumentedTest",
            "Top17ProductivitySensoryE2EComposeTest",
            "InvisibleForcesAndCoachInstrumentedTest",
            "Wave11FrontierLowRamAndPqQrInstrumentedTest",
            "Wave12FrontierShieldOutageAndCareInstrumentedTest",
            "Wave13EndpointEnablementAndPolishInstrumentedTest",
        ):
            self.assertNotIn(
                f"design.selfware.substrate.{required_headless_suite}",
                ci_yml,
                msg=f"Headless-compatible suite {required_headless_suite} must NOT be excluded in mobile-ci.yml",
            )

        # Verify explicit non-tautological on-device tested APK SHA-256 flags are wired from on_device_post_test_sha256.json
        self.assertGreaterEqual(ci_yml.count('--tested-apk-sha256 "${INSTALLED_DEVICE_APK_SHA256}"'), 3)
        self.assertGreaterEqual(ci_yml.count('--tested-test-apk-sha256 "${INSTALLED_DEVICE_TEST_APK_SHA256}"'), 3)

    def test_zero_fstring_backslashes_and_stdlib_only_imports(self) -> None:
        stdlib_allowed = {
            "__future__",
            "argparse",
            "ast",
            "contextlib",
            "datetime",
            "hashlib",
            "hmac",
            "io",
            "json",
            "os",
            "pathlib",
            "re",
            "struct",
            "subprocess",
            "sys",
            "tempfile",
            "typing",
            "unittest",
            "verify_mobile_artifact_bound_evidence",
            "xml",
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
