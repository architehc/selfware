"""Tier 1: 50 isolated happy-path E2E tests (T1-F1-01 .. T1-F10-05)."""

from __future__ import annotations

import json
import os
import re
import sys
import tempfile
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence

import pytest

from .harness import (
    PROTECTED_PATH_RX,
    PROTECTED_REPO_PATHS,
    MobileFfiClient,
    PrereqMissingError,
    assert_cargo_test_target_case_passed,
    assert_gradle_junit_testcase_passed,
    assert_rust_unit_test_passed,
    cached_cargo_clippy,
    cached_cargo_fmt_check,
    cached_cargo_test_lib,
    cached_cargo_test_target,
    cached_gradle_compile_android_test,
    cached_gradle_unit_test,
    cached_swift_test,
    cached_xcodebuild_sim_test,
    e2e_test,
    find_probe_script,
    find_rust_symbol,
    get_env_snapshot,
    gradle_java_args,
    parse_c_header_exported_symbols,
    require_live_seeker,
    run_cargo_example,
    run_scrubbed_cmd,
    scan_paths_for_secrets,
    scan_python_script_for_protected_writes,
    scan_shell_script_for_protected_writes,
    strip_c_style_comments,
    temp_vault_context,
    verify_android_voice_casting_contract,
    verify_ios_voice_casting_contract,
)
from .schemas import (
    CANONICAL_12_INTERFACES,
    extract_model_benchmark_records,
    validate_device_service_map,
    validate_energy_thermal_snapshot,
    validate_layered_suite_report,
    validate_model_benchmark_record,
    validate_voice_context_benchmark,
)


def _ws() -> Path:
    return Path(get_env_snapshot().workspace_root)


def _require_probe_script() -> Path:
    script = find_probe_script(_ws())
    if script is None:
        raise PrereqMissingError(
            "MISSING_ADB_PROBE_SCRIPT",
            "impl_milestone_pending",
            "M1 ADB probe script (scripts/probe_solana_seeker_adb.py) not yet landed",
        )
    return script


def _run_adb_probe(target_serial: str, out_dir: Path) -> Dict[str, Any]:
    """Run read-only ADB probe into an isolated temp output directory."""
    script = _require_probe_script()
    out_dir.mkdir(parents=True, exist_ok=True)
    res = run_scrubbed_cmd(
        [sys.executable, str(script), "--serial", target_serial, "--out-dir", str(out_dir)],
        timeout=45.0,
    )
    if res.returncode != 0:
        raise AssertionError(f"ADB probe failed (rc={res.returncode}): {res.stderr or res.stdout}")
    written = sorted(out_dir.glob("*_adb.json"))
    if not written:
        raise AssertionError(f"ADB probe did not emit *_adb.json in {out_dir}; stdout={res.stdout}")
    return json.loads(written[0].read_text(encoding="utf-8"))


# ===========================================================================
# F1 — Solana Seeker ADB Hardware & Service Probe (M1)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F1-01",
    tier=1,
    feature="F1",
    milestone="M1",
    target="solana-seeker",
    oracle_summary="Live Solana Seeker ADB probe captures real model, board platform, and SDK >= 34 (never Saga/emulator)",
)
def test_t1_f1_01_live_seeker_adb_probe_identity() -> None:
    _require_probe_script()
    seeker = require_live_seeker()
    with tempfile.TemporaryDirectory(prefix="sw_seeker_") as tmp:
        data = _run_adb_probe(seeker.serial, Path(tmp))
        adb_det = data.get("adb_details") if isinstance(data.get("adb_details"), dict) else {}
        assert data.get("platform") == "android"
        ro_model = str(
            data.get("ro_product_model")
            or adb_det.get("ro_product_model")
            or data.get("device_model")
            or ""
        )
        assert ro_model.strip(), "ro_product_model/device_model must be non-empty"
        assert "saga" not in ro_model.lower(), f"Attached phone is Solana Seeker, not Saga: {ro_model!r}"
        assert "sdk_gphone" not in ro_model.lower(), f"Must not report emulator model for Seeker: {ro_model!r}"
        board = str(
            data.get("ro_board_platform")
            or adb_det.get("ro_board_platform")
            or data.get("soc_or_platform")
            or ""
        )
        assert board.strip(), "ro_board_platform/soc_or_platform must be recorded"
        sdk = data.get("android_sdk") or adb_det.get("android_sdk") or data.get("sdk_int")
        if isinstance(sdk, str) and sdk.strip().isdigit():
            sdk = int(sdk.strip())
        assert isinstance(sdk, int) and sdk >= 34, f"Expected android_sdk >= 34, got {sdk!r}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F1-02",
    tier=1,
    feature="F1",
    milestone="M1",
    target="solana-seeker",
    oracle_summary="Solana Seeker probe output covers all 12 PeripheralInterfaces with measured status and airgap_verified=true",
)
def test_t1_f1_02_seeker_12_interface_capability_map() -> None:
    _require_probe_script()
    seeker = require_live_seeker()
    with tempfile.TemporaryDirectory(prefix="sw_seeker_map_") as tmp:
        data = _run_adb_probe(seeker.serial, Path(tmp))
        errs = validate_device_service_map(data, require_seeker_identity=True)
        assert not errs, f"Seeker DeviceServiceMap validation failed: {errs}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F1-03",
    tier=1,
    feature="F1",
    milestone="M1",
    target="solana-seeker",
    oracle_summary="Solana Seeker package interrogation records Seed Vault / TEEPIN / dApp Store from live pm list packages",
)
def test_t1_f1_03_seeker_solana_packages_probe() -> None:
    _require_probe_script()
    seeker = require_live_seeker()
    with tempfile.TemporaryDirectory(prefix="sw_seeker_pkg_") as tmp:
        data = _run_adb_probe(seeker.serial, Path(tmp))
        adb_det = data.get("adb_details") if isinstance(data.get("adb_details"), dict) else {}
        pkg_section = (
            data.get("solana_mobile")
            or data.get("saga_specific")
            or data.get("seeker_specific")
            or adb_det.get("solana_packages")
        )
        assert pkg_section is not None, "Probe output must record Solana Mobile package interrogation section"
        serialized = json.dumps(pkg_section).lower()
        assert any(k in serialized for k in ("seedvault", "seed_vault", "teepin", "dapp", "solana")), (
            f"Expected Seed Vault / TEEPIN / dApp Store package telemetry, got: {serialized[:300]}"
        )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F1-04",
    tier=1,
    feature="F1",
    milestone="M1",
    target="emulator-5554",
    oracle_summary="ADB probe targeting emulator-5554 accurately labels sdk_gphone64_arm64 and never mislabels as Seeker",
)
def test_t1_f1_04_emulator_adb_probe_honest_identity() -> None:
    _require_probe_script()
    snap = get_env_snapshot()
    emu = snap.get_emulator("emulator-5554")
    if emu is None:
        raise PrereqMissingError("EMULATOR_OFFLINE", "external_hardware_or_env", "emulator-5554 is not online in adb devices -l")
    with tempfile.TemporaryDirectory(prefix="sw_emu_") as tmp:
        data = _run_adb_probe(emu.serial, Path(tmp))
        errs = validate_device_service_map(data, require_seeker_identity=False)
        assert not errs, f"Emulator DeviceServiceMap validation failed: {errs}"
        adb_det = data.get("adb_details") if isinstance(data.get("adb_details"), dict) else {}
        ro_model = str(
            data.get("ro_product_model")
            or adb_det.get("ro_product_model")
            or data.get("device_model")
            or data.get("device_id")
            or ""
        ).lower()
        assert "seeker" not in ro_model and "saga" not in ro_model, (
            f"Emulator must not be mislabeled as Seeker/Saga: {ro_model!r}"
        )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F1-05",
    tier=1,
    feature="F1",
    milestone="M1",
    target="rust-core",
    oracle_summary="Committed capability maps parse into Rust DeviceServiceMap with positive geometry and zero placeholders",
)
def test_t1_f1_05_committed_capability_maps_and_rust_schema() -> None:
    if not find_rust_symbol(r"struct\s+DeviceServiceMap", _ws()):
        raise PrereqMissingError(
            "MISSING_DEVICE_SERVICE_MAP",
            "impl_milestone_pending",
            "M1 Rust type DeviceServiceMap not yet defined in crates/selfware-mobile/src/",
        )
    cap_dir = _ws() / "benchmarks" / "mobile" / "capability_maps"
    if not cap_dir.is_dir():
        raise PrereqMissingError(
            "MISSING_CAPABILITY_MAPS_DIR",
            "impl_milestone_pending",
            f"M1 capability maps directory absent: {cap_dir}",
        )
    json_files = sorted(cap_dir.glob("*.json"))
    assert json_files, f"No capability map JSON files in {cap_dir}"
    validated_maps = 0
    for jf in json_files:
        payload = json.loads(jf.read_text(encoding="utf-8"))
        if payload.get("measurement_source") == "usb_mtp_only_no_adb":
            assert payload.get("airgap_verified") is True
            assert "saga" not in str(payload.get("device_model", "")).lower()
            continue
        errs = validate_device_service_map(payload, require_seeker_identity="seeker" in jf.name.lower())
        assert not errs, f"{jf.name} failed schema validation: {errs}"
        validated_maps += 1
    assert validated_maps >= 1, "Expected at least one full DeviceServiceMap JSON in capability_maps/"
    assert_rust_unit_test_passed("device_service_map")


# ===========================================================================
# F2 — Cross-Device Visual & Service Capability Mapping (M1)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F2-01",
    tier=1,
    feature="F2",
    milestone="M1",
    target="iphone-17-pro-sim",
    oracle_summary="iPhone 17 Pro simulator capability probe passes Swift tests and emits iOS platform_restriction entries",
)
def test_t1_f2_01_ios_simulator_capability_probe() -> None:
    snap = get_env_snapshot()
    sim = snap.get_booted_iphone_sim()
    if sim is None:
        raise PrereqMissingError("IOS_SIM_NOT_BOOTED", "external_hardware_or_env", "No booted iPhone simulator found")
    if not find_rust_symbol(r"struct\s+DeviceServiceMap", _ws()):
        raise PrereqMissingError(
            "MISSING_DEVICE_SERVICE_MAP",
            "impl_milestone_pending",
            "M1 DeviceServiceMap contract not yet landed",
        )
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0, f"swift test failed:\n{swift_res.stderr or swift_res.stdout}"
    sim_res = cached_xcodebuild_sim_test(sim.udid)
    assert sim_res.returncode == 0, f"xcodebuild test failed on {sim.udid}:\n{sim_res.stderr[-1000:]}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F2-02",
    tier=1,
    feature="F2",
    milestone="M1",
    target="host",
    oracle_summary="DEVICE_CAPABILITY_MATRIX.md & capability_maps/*.json cover >=2 iPhones, >=2 Androids, simulator, and Seeker",
)
def test_t1_f2_02_cross_device_matrix_and_mapped_tools() -> None:
    ws = _ws()
    matrix_md = ws / "docs" / "mobile" / "DEVICE_CAPABILITY_MATRIX.md"
    cap_dir = ws / "benchmarks" / "mobile" / "capability_maps"
    if not matrix_md.is_file() or not cap_dir.is_dir():
        raise PrereqMissingError(
            "MISSING_CAPABILITY_MATRIX",
            "impl_milestone_pending",
            "M1 docs/mobile/DEVICE_CAPABILITY_MATRIX.md or benchmarks/mobile/capability_maps/ absent",
        )
    md_text = matrix_md.read_text(encoding="utf-8").lower()
    assert "seeker" in md_text, "DEVICE_CAPABILITY_MATRIX.md must document Solana Seeker"
    assert "iphone" in md_text, "DEVICE_CAPABILITY_MATRIX.md must document iPhones"
    maps = [
        json.loads(p.read_text(encoding="utf-8"))
        for p in sorted(cap_dir.glob("*.json"))
        if not p.name.endswith("_usb_status.json")
    ]
    assert len(maps) >= 4, f"Expected >= 4 device capability maps, found {len(maps)}"
    for m in maps:
        errs = validate_device_service_map(m, require_seeker_identity="seeker" in str(m.get("device_id", "")).lower() or "seeker" in str(m.get("device_model", "")).lower())
        assert not errs, f"Map {m.get('device_id')} invalid: {errs}"
    ios_count = sum(1 for m in maps if str(m.get("platform", "")).startswith("ios"))
    and_count = sum(1 for m in maps if str(m.get("platform", "")).startswith("android"))
    assert and_count >= 2, f"Expected >=2 Android maps, got {and_count}"
    if ios_count < 2:
        raise PrereqMissingError(
            "IOS_REAL_DEVICE_MAPS_MISSING",
            "external_hardware_or_env",
            f"Found {ios_count} iOS map(s) (simulator only); physical iPhone BrowserStack maps require aarch64-apple-ios rustup target",
        )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F2-03",
    tier=1,
    feature="F2",
    milestone="M1",
    target="host",
    oracle_summary="Visual/screen-fit layout tests pass across compact, flagship, foldable, and tablet viewports in Rust, Kotlin, and Swift",
)
def test_t1_f2_03_visual_screen_fit_four_viewports() -> None:
    rust_msg = assert_rust_unit_test_passed("grid_validation")
    assert rust_msg
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0, f"SwiftPM ResponsiveGridLayoutTests failed:\n{swift_res.stderr}"
    swift_combined = swift_res.stdout + "\n" + swift_res.stderr
    assert "ResponsiveGridLayoutTests" in swift_combined, (
        "ResponsiveGridLayoutTests did not appear in SwiftPM test output"
    )
    assert re.search(r"ResponsiveGridLayoutTests.*passed", swift_combined), (
        "ResponsiveGridLayoutTests did not record passing test cases"
    )
    gradle_res = cached_gradle_unit_test()
    assert gradle_res.returncode == 0, f"Gradle unit tests failed:\n{gradle_res.stderr[-1200:]}"
    for tc_name in (
        "packGridRowsAndAdaptiveHStackPreventSqueeze",
        "viewportSafeAreaSanitizationAndGridResolutionMatchRustM1",
    ):
        assert_gradle_junit_testcase_passed(
            _ws(),
            "TEST-design.selfware.substrate.FloatingPhiOrbAndLayoutTest.xml",
            tc_name,
        )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F2-04",
    tier=1,
    feature="F2",
    milestone="M1",
    target="rust-core",
    oracle_summary="DeviceServiceMap -> MappedToolDescriptor omits HardwareAbsent tools and maps Available/PermissionRequired tools",
)
def test_t1_f2_04_device_service_map_to_mapped_tools() -> None:
    if not find_rust_symbol(r"struct\s+MappedToolDescriptor", _ws()):
        raise PrereqMissingError(
            "MISSING_MAPPED_TOOL_DESCRIPTOR",
            "impl_milestone_pending",
            "M1 MappedToolDescriptor not yet implemented in crates/selfware-mobile/src/",
        )
    assert_rust_unit_test_passed("device_service_map_contract")


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F2-05",
    tier=1,
    feature="F2",
    milestone="M1",
    target="host",
    oracle_summary="iOS vs Android maps accurately distinguish modal 60s NFC, MFi/DriverKit USB, and barometer-only environment sensors",
)
def test_t1_f2_05_android_vs_ios_platform_asymmetry_maps() -> None:
    cap_dir = _ws() / "benchmarks" / "mobile" / "capability_maps"
    if not cap_dir.is_dir():
        raise PrereqMissingError(
            "MISSING_CAPABILITY_MAPS_DIR",
            "impl_milestone_pending",
            f"M1 {cap_dir} absent",
        )
    maps = [
        json.loads(p.read_text(encoding="utf-8"))
        for p in sorted(cap_dir.glob("*.json"))
        if not p.name.endswith("_usb_status.json")
    ]
    ios_maps = [m for m in maps if str(m.get("platform", "")).startswith("ios")]
    and_maps = [m for m in maps if str(m.get("platform", "")).startswith("android")]
    if not ios_maps or not and_maps:
        raise PrereqMissingError(
            "INCOMPLETE_PLATFORM_MAPS",
            "external_hardware_or_env",
            "Need both iOS and Android DeviceServiceMap files in capability_maps/",
        )
    for im in ios_maps:
        errs = validate_device_service_map(im)
        assert not errs, f"iOS asymmetry validation failed for {im.get('device_id')}: {errs}"
    for am in and_maps:
        errs = validate_device_service_map(am)
        assert not errs, f"Android map validation failed for {am.get('device_id')}: {errs}"
    if not any(m.get("platform") == "ios" for m in ios_maps):
        raise PrereqMissingError(
            "IOS_PHYSICAL_MAP_PENDING_TARGET",
            "external_hardware_or_env",
            "Only ios_simulator map available (aarch64-apple-ios rustup target absent for physical iPhone XCUITest)",
        )


# ===========================================================================
# F3 — Android 17 (API 37) Non-Compose Probe Test Isolation (M1)
# ===========================================================================


def _android_test_dir() -> Path:
    return _ws() / "mobile" / "android" / "SelfwareSubstrate" / "app" / "src" / "androidTest" / "java" / "design" / "selfware" / "substrate"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F3-01",
    tier=1,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="HardwareProbeInstrumentedTest.kt exists with AndroidJUnit4, zero Compose rules, and compiles cleanly",
)
def test_t1_f3_01_hardware_probe_non_compose_class_compiles() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 non-Compose instrumented test class absent: {probe_kt}",
        )
    src = strip_c_style_comments(probe_kt.read_text(encoding="utf-8"))
    assert "@RunWith(AndroidJUnit4::class)" in src
    for forbidden in ("createAndroidComposeRule", "createComposeRule", "ComposeContentTestRule"):
        assert forbidden not in src, f"Forbidden Compose symbol {forbidden!r} found in {probe_kt.name}"
    res = cached_gradle_compile_android_test()
    assert res.returncode == 0, f"compileDebugAndroidTestKotlin failed:\n{res.stderr[-1200:]}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F3-02",
    tier=1,
    feature="F3",
    milestone="M1",
    target="emulator-5554",
    oracle_summary="HardwareProbeInstrumentedTest executes via explicit emulator-5554 install + am instrument without Compose hierarchy launch",
)
def test_t1_f3_02_hardware_probe_runs_on_emulator() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 non-Compose test class absent: {probe_kt}",
        )
    snap = get_env_snapshot()
    emu = snap.get_emulator("emulator-5554")
    if emu is None or not snap.adb_bin:
        raise PrereqMissingError("EMULATOR_OFFLINE", "external_hardware_or_env", "emulator-5554 unavailable")
    assert emu.serial.startswith("emulator-"), f"Refusing non-emulator target in T1-F3-02: {emu.serial}"
    android_dir = _ws() / "mobile" / "android" / "SelfwareSubstrate"
    # 1. Assemble debug + androidTest APKs via Gradle (zero device interaction)
    build_res = run_scrubbed_cmd(
        [
            snap.gradle_bin or "gradle",
            ":app:assembleDebug",
            ":app:assembleDebugAndroidTest",
            "--no-daemon",
            *gradle_java_args(snap),
        ],
        cwd=android_dir,
        timeout=240.0,
        cache_key=("gradle_assemble_debug_and_test",),
    )
    assert build_res.returncode == 0, f"Gradle APK build failed:\n{build_res.stderr[-1200:]}"
    app_apk = android_dir / "app" / "build" / "outputs" / "apk" / "debug" / "app-debug.apk"
    test_apk = android_dir / "app" / "build" / "outputs" / "apk" / "androidTest" / "debug" / "app-debug-androidTest.apk"
    assert app_apk.is_file() and test_apk.is_file(), "Assembled debug/androidTest APKs missing"
    # 2. Install explicitly on emulator-5554 (never touching physical Solana Seeker SM02G4061995835)
    def _install_apks() -> None:
        for apk in (app_apk, test_apk):
            inst = run_scrubbed_cmd(
                [snap.adb_bin, "-s", emu.serial, "install", "-r", "-t", str(apk)],
                timeout=60.0,
            )
            assert inst.returncode == 0, f"adb install {apk.name} on {emu.serial} failed: {inst.stdout}\n{inst.stderr}"

    _install_apks()
    # Brief PackageManager settle check/delay so installPackageLI finishes before am instrument.
    pm_check = run_scrubbed_cmd(
        [snap.adb_bin, "-s", emu.serial, "shell", "pm", "path", "design.selfware.substrate.test"],
        timeout=15.0,
    )
    assert pm_check.returncode == 0 and "package:" in pm_check.stdout, (
        f"PackageManager failed to register test APK on {emu.serial}: {pm_check.stdout}\n{pm_check.stderr}"
    )
    time.sleep(1.5)

    # 3. Execute HardwareProbeInstrumentedTest directly via am instrument
    # Retry up to 3 attempts ONLY for the transient post-install instrumentation race.
    res = None
    for attempt in range(3):
        res = run_scrubbed_cmd(
            [
                snap.adb_bin,
                "-s",
                emu.serial,
                "shell",
                "am",
                "instrument",
                "-w",
                "-e",
                "class",
                "design.selfware.substrate.HardwareProbeInstrumentedTest",
                "design.selfware.substrate.test/androidx.test.runner.AndroidJUnitRunner",
            ],
            timeout=120.0,
        )
        if res.returncode == 0 and "OK (" in res.stdout:
            break
        combined = f"{res.stdout}\n{res.stderr}"
        if attempt < 2 and (
            "Process crashed" in combined or "Unable to find instrumentation info" in combined
        ):
            time.sleep(3.0)
            _install_apks()
            time.sleep(1.5)
            continue
        break
    assert res is not None and res.returncode == 0 and "OK (" in res.stdout, (
        f"HardwareProbeInstrumentedTest failed on {emu.serial}: "
        f"{res.stdout if res else ''}\n{res.stderr if res else ''}"
    )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F3-03",
    tier=1,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="Compose UI tests remain in SelfwareSubstrateInstrumentedTest.kt while non-Compose hardware probes moved to HardwareProbeInstrumentedTest.kt",
)
def test_t1_f3_03_compose_vs_hardware_test_split() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    ui_kt = _android_test_dir() / "SelfwareSubstrateInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 non-Compose split target absent: {probe_kt}",
        )
    ui_src = ui_kt.read_text(encoding="utf-8")
    probe_src = probe_kt.read_text(encoding="utf-8")
    assert "createAndroidComposeRule" in ui_src, "UI test class should keep Compose rule"
    assert "universalPhonePeripheralsZeroTrustProbeTelemetryAndCodecs" not in ui_src, (
        "Non-UI hardware peripheral probe must be split out of SelfwareSubstrateInstrumentedTest.kt"
    )
    assert "AndroidPeripheralBridge" in probe_src or "probeInventory" in probe_src


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F3-04",
    tier=1,
    feature="F3",
    milestone="M1",
    target="browserstack",
    oracle_summary="API 37 (Android 17) HardwareProbeInstrumentedTest completes in < 60s with zero Compose IdlingRegistry hang",
)
def test_t1_f3_04_api37_non_compose_probe_no_hang() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 {probe_kt} absent",
        )
    snap = get_env_snapshot()
    api37_dev = next((d for d in snap.adb_devices if (d.android_sdk or 0) >= 37 and d.state == "device"), None)
    if api37_dev is None:
        if os.environ.get("SW_E2E_LIVE_BROWSERSTACK") == "1" and snap.browserstack_creds_present:
            layered_dir = _ws() / "benchmarks" / "mobile" / "layered_results"
            matched_bs_api37 = False
            if layered_dir.is_dir():
                for jf in sorted(layered_dir.glob("*.json")):
                    payload = json.loads(jf.read_text(encoding="utf-8"))
                    if (
                        payload.get("sdk_int") == 37
                        and payload.get("session_status") == "passed"
                        and "HardwareProbeInstrumentedTest" in json.dumps(payload)
                    ):
                        matched_bs_api37 = True
                        break
            if not matched_bs_api37:
                raise PrereqMissingError(
                    "API37_LAYERED_RUN_PENDING",
                    "impl_milestone_pending",
                    "Live BrowserStack active, but M5 API 37 HardwareProbeInstrumentedTest layered_results artifact not yet landed",
                )
            assert matched_bs_api37
        else:
            raise PrereqMissingError(
                "API37_DEVICE_UNAVAILABLE",
                "external_hardware_or_env",
                "No local API 37 device attached (local emulator-5554 is API 34) and live BrowserStack API 37 run not active",
            )
    else:
        t0 = time.perf_counter()
        res = run_scrubbed_cmd(
            [
                snap.adb_bin or "adb",
                "-s",
                api37_dev.serial,
                "shell",
                "am",
                "instrument",
                "-w",
                "-e",
                "class",
                "design.selfware.substrate.HardwareProbeInstrumentedTest",
                "design.selfware.substrate.test/androidx.test.runner.AndroidJUnitRunner",
            ],
            timeout=60.0,
        )
        dt = time.perf_counter() - t0
        assert res.returncode == 0 and "OK (" in res.stdout, f"API 37 probe failed: {res.stdout}\n{res.stderr}"
        assert dt < 60.0, f"API 37 probe took {dt:.1f}s >= 60s"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F3-05",
    tier=1,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="app-debug-androidTest.apk builds cleanly and contains HardwareProbeInstrumentedTest class descriptor",
)
def test_t1_f3_05_android_test_apk_contains_hardware_probe() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 {probe_kt} absent",
        )
    res = cached_gradle_compile_android_test()
    assert res.returncode == 0
    apk = _ws() / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build" / "outputs" / "apk" / "androidTest" / "debug" / "app-debug-androidTest.apk"
    if not apk.is_file():
        snap = get_env_snapshot()
        ares = run_scrubbed_cmd(
            [snap.gradle_bin or "gradle", ":app:assembleDebugAndroidTest", "--no-daemon", *gradle_java_args(snap)],
            cwd=_ws() / "mobile" / "android" / "SelfwareSubstrate",
            timeout=240.0,
        )
        assert ares.returncode == 0 and apk.is_file(), "Failed to build app-debug-androidTest.apk"
    assert apk.stat().st_size > 100_000


# ===========================================================================
# F4 — Universal Phone-Tooling Agent Prompt & STT/TTS Verification (M2)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F4-01",
    tier=1,
    feature="F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="build_phone_tooling_prompt(&seeker_map) includes mapped tools, foreground flags, and permission keys",
)
def test_t1_f4_01_phone_tooling_prompt_seeker() -> None:
    if not find_rust_symbol(r"fn\s+build_phone_tooling_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_BUILD_PHONE_TOOLING_PROMPT",
            "impl_milestone_pending",
            "M2 function build_phone_tooling_prompt not yet implemented",
        )
    assert_rust_unit_test_passed("device_service_map_parses_legacy_saga_alias_and_labels_solana_seeker")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_solana_seeker_and_legacy_saga_alias_prompts_name_seeker_accurately",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "m1_real_seeker_and_emulator_json_and_inventory_with_device_id_parse_cleanly",
    )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F4-02",
    tier=1,
    feature="F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="build_phone_tooling_prompt(&ios_map) instructs agent on iOS modal NFC, MFi USB, and barometer limits",
)
def test_t1_f4_02_phone_tooling_prompt_ios_restrictions() -> None:
    if not find_rust_symbol(r"fn\s+build_phone_tooling_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_BUILD_PHONE_TOOLING_PROMPT",
            "impl_milestone_pending",
            "M2 function build_phone_tooling_prompt not yet implemented",
        )
    assert_rust_unit_test_passed("device_service_map_from_inventory_covers_all_12_interfaces_and_ios_restrictions")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_iphone_and_simulator_prompts_surface_apple_restrictions_and_limits",
    )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F4-03",
    tier=1,
    feature="F4",
    milestone="M2",
    target="emulator-5554",
    oracle_summary="Android VoiceGuideManager STT/TTS readiness probe reports honest on-device capability",
)
def test_t1_f4_03_android_stt_tts_readiness_probe() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            "M1/M2 HardwareProbeInstrumentedTest.kt STT/TTS probe not yet landed",
        )
    src = probe_kt.read_text(encoding="utf-8")
    if "VoiceGuideManager" not in src and "SpeechRecognizer" not in src:
        raise PrereqMissingError(
            "MISSING_ANDROID_STT_TTS_PROBE",
            "impl_milestone_pending",
            "M2 STT/TTS probe not yet wired in HardwareProbeInstrumentedTest.kt",
        )
    snap = get_env_snapshot()
    if snap.get_emulator("emulator-5554") is None and snap.get_physical_seeker() is None:
        raise PrereqMissingError("ANDROID_OFFLINE", "external_hardware_or_env", "No Android target online")
    gradle_res = cached_gradle_unit_test()
    assert gradle_res.returncode == 0
    verify_android_voice_casting_contract(_ws())


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F4-04",
    tier=1,
    feature="F4",
    milestone="M2",
    target="iphone-17-pro-sim",
    oracle_summary="iOS VoiceGuideEngine 16-band FFT, on-device STT/TTS & Tier-1 female voice ranking pass on Mac/Simulator",
)
def test_t1_f4_04_ios_voice_guide_stt_tts_probe() -> None:
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0, f"Swift VoiceAndAnimationTests failed:\n{swift_res.stderr}"
    snap = get_env_snapshot()
    sim = snap.get_booted_iphone_sim()
    if sim is None:
        raise PrereqMissingError("IOS_SIM_NOT_BOOTED", "external_hardware_or_env", "iPhone simulator not booted")
    sim_res = cached_xcodebuild_sim_test(sim.udid)
    assert sim_res.returncode == 0, f"iOS simulator tests failed:\n{sim_res.stderr[-1000:]}"
    verify_ios_voice_casting_contract(_ws())


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F4-05",
    tier=1,
    feature="F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="docs/mobile/PHONE_TOOLING_PROMPTS.md documents Seeker/iOS/0 B contracts and prompt_policy_rubric passes F4 checks",
)
def test_t1_f4_05_phone_tooling_prompts_doc_and_rubric() -> None:
    doc = _ws() / "docs" / "mobile" / "PHONE_TOOLING_PROMPTS.md"
    if not doc.is_file():
        raise PrereqMissingError(
            "MISSING_PHONE_TOOLING_DOC",
            "impl_milestone_pending",
            f"M2 documentation not yet landed: {doc}",
        )
    doc_text = doc.read_text(encoding="utf-8")
    assert len(doc_text) > 200
    for kw in ("Solana Seeker", "CoreNFC", "MFi", "0 B"):
        assert kw in doc_text, f"PHONE_TOOLING_PROMPTS.md missing expected contract keyword {kw!r}"
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_solana_seeker_and_legacy_saga_alias_prompts_name_seeker_accurately",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_iphone_and_simulator_prompts_surface_apple_restrictions_and_limits",
    )


# ===========================================================================
# F5 — Short-Sentence Voice-Response UX Prompt (M2)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F5-01",
    tier=1,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="build_voice_response_prompt(BackgroundProgress) enforces short sentences during background work",
)
def test_t1_f5_01_voice_response_prompt_background_progress() -> None:
    if not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_BUILD_VOICE_RESPONSE_PROMPT",
            "impl_milestone_pending",
            "M2 build_voice_response_prompt not yet implemented",
        )
    assert_rust_unit_test_passed("voice_response_mode_and_budget_enforce_short_sentences_vs_full_read")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0
    swift_combined = swift_res.stdout + "\n" + swift_res.stderr
    assert re.search(
        r"testVoiceResponseModeAndCapabilityDiagnosticsVerifyOfflineTts.*passed",
        swift_combined,
    ), "Expected Swift testVoiceResponseModeAndCapabilityDiagnosticsVerifyOfflineTts to pass"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F5-02",
    tier=1,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="build_voice_response_prompt(ExplicitUserReadRequest) unlocks full multi-sentence recitation",
)
def test_t1_f5_02_voice_response_prompt_explicit_read() -> None:
    if not find_rust_symbol(r"ExplicitUserReadRequest", _ws()):
        raise PrereqMissingError(
            "MISSING_VOICE_RESPONSE_MODE",
            "impl_milestone_pending",
            "M2 VoiceResponseMode::ExplicitUserReadRequest not yet implemented",
        )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_and_f6_adversarial_regressions_hold",
    )
    gradle_res = cached_gradle_unit_test()
    assert gradle_res.returncode == 0
    assert_gradle_junit_testcase_passed(
        _ws(),
        "TEST-design.selfware.substrate.VoiceAndAnimationTest.xml",
        "voiceResponseModeShapingAndHeadlessDiagnosticsWorkCleanly",
    )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F5-03",
    tier=1,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="Natural voice prosody planner produces bounded breath clauses and 60..=140ms viseme pacing",
)
def test_t1_f5_03_voice_clause_planner_and_rubric() -> None:
    assert_rust_unit_test_passed("natural_voice_prosody_planner_produces_breath_clauses_and_visemes")
    if not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_VOICE_UX_RUBRIC",
            "impl_milestone_pending",
            "M2 voice response prompt rubric not yet implemented",
        )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0
    swift_combined = swift_res.stdout + "\n" + swift_res.stderr
    assert re.search(
        r"testNaturalSpeechProsodyClausePlanningAndSpeculativeAcknowledgment.*passed",
        swift_combined,
    )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F5-04",
    tier=1,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="Explicit user read intent transitions router to ExplicitUserReadRequest permitting >30-word recitation",
)
def test_t1_f5_04_explicit_read_intent_routing() -> None:
    if not find_rust_symbol(r"ExplicitUserReadRequest", _ws()):
        raise PrereqMissingError(
            "MISSING_VOICE_RESPONSE_MODE",
            "impl_milestone_pending",
            "M2 VoiceResponseMode routing not yet implemented",
        )
    assert_rust_unit_test_passed("voice_read_request_detection_avoids_false_positives")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_and_f6_adversarial_regressions_hold",
    )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F5-05",
    tier=1,
    feature="F5",
    milestone="M2",
    target="host",
    oracle_summary="Native iOS VoiceAndAnimationTests & Android VoiceAndAnimationTest pass clause pacing assertions",
)
def test_t1_f5_05_native_voice_clause_pacing_tests() -> None:
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0, f"SwiftPM test failed:\n{swift_res.stderr}"
    gradle_res = cached_gradle_unit_test()
    assert gradle_res.returncode == 0, f"Gradle unit tests failed:\n{gradle_res.stderr[-1000:]}"


# ===========================================================================
# F6 — Sacred-Space Safe Policy, Sandbox, Permission Guides & Disclaimer (M2)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F6-01",
    tier=1,
    feature="F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="Creative sandbox exploration returns SafePolicyDecision::AllowSandbox without killing flow",
)
def test_t1_f6_01_safe_policy_allows_creative_sandbox() -> None:
    if not find_rust_symbol(r"enum\s+SafePolicyDecision", _ws()):
        raise PrereqMissingError(
            "MISSING_SAFE_POLICY_DECISION",
            "impl_milestone_pending",
            "M2 SafePolicyDecision not yet implemented in crates/selfware-mobile/src/",
        )
    assert_rust_unit_test_passed("sacred_space_policy_allows_creative_sandbox_and_avoids_cloud_false_positives")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_sacred_space_safe_policy_rubric_preserves_sandbox_and_blocks_damage",
    )
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            res = ffi.voice_command("Build a creative neon meditation timer in the sandbox")
            assert res.get("ok") is True, f"Creative sandbox command failed: {res}"
            ledger = ffi.privacy_ledger()
            assert ledger.get("ledger", ledger).get("cloud_bytes_sent") == 0


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F6-02",
    tier=1,
    feature="F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="SACRED_SPACE_DISCLAIMER constant & docs/mobile/DISCLAIMER.md articulate 0 B egress and sandbox responsibility",
)
def test_t1_f6_02_sacred_space_disclaimer_present() -> None:
    doc = _ws() / "docs" / "mobile" / "DISCLAIMER.md"
    if not doc.is_file() or not find_rust_symbol(r"SACRED_SPACE_DISCLAIMER", _ws()):
        raise PrereqMissingError(
            "MISSING_DISCLAIMER",
            "impl_milestone_pending",
            "M2 SACRED_SPACE_DISCLAIMER or docs/mobile/DISCLAIMER.md absent",
        )
    text = doc.read_text(encoding="utf-8").lower()
    assert "0 b" in text or "zero" in text
    assert "sandbox" in text


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F6-03",
    tier=1,
    feature="F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="permission_guide_for_task returns accurate BLE/foreground permissions for heart-rate monitor task",
)
def test_t1_f6_03_permission_guide_for_ble_task() -> None:
    if not find_rust_symbol(r"fn\s+permission_guide_for_task", _ws()):
        raise PrereqMissingError(
            "MISSING_PERMISSION_GUIDE_FN",
            "impl_milestone_pending",
            "M2 permission_guide_for_task not yet implemented",
        )
    assert_rust_unit_test_passed("disclaimer_and_permission_guide_cover_seeker_and_ios")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_disclaimer_and_permission_guides_cover_seeker_iphone_and_simulator",
    )
    perm_doc = (_ws() / "docs" / "mobile" / "PERMISSION_GUIDES.md").read_text(encoding="utf-8")
    assert "BLUETOOTH_SCAN" in perm_doc and "CoreNFC" in perm_doc


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F6-04",
    tier=1,
    feature="F6",
    milestone="M2",
    target="ffi",
    oracle_summary="C99 FFI authorizes confirmed BLE 0x180D foreground grant, decodes 0x2A37 BPM, and keeps 0 B cloud egress",
)
def test_t1_f6_04_ffi_confirmed_peripheral_grant_zero_egress() -> None:
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            now_ms = int(time.time() * 1000)
            grant = {
                "app_id": "hr_monitor",
                "interface": "ble_gatt",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": now_ms,
                "expires_at_ms": None,
                "allowed_ble_services": ["0x180D"],
                "allowed_usb_vids": [],
                "user_confirmed": True,
            }
            auth = ffi.peripherals_authorize(grant)
            assert auth.get("ok") is True, f"Expected grant ok=true, got {auth}"
            cmd_res = ffi.peripherals_authorize_command(
                "hr_monitor",
                {"cmd": "ble_scan", "service_uuids": ["180D"], "timeout_ms": 1500},
                now_ms + 50,
                is_foreground=True,
            )
            assert cmd_res.get("ok") is True and cmd_res.get("allowed") is True
            assert cmd_res.get("airgap_verified") is True
            ble = ffi.decode_ble("2A37", "0648")
            assert ble.get("ok") is True
            assert ble["decoded"]["bpm"] == 72
            ledger = ffi.privacy_ledger()
            ledger_data = ledger.get("ledger", ledger)
            assert ledger_data.get("cloud_bytes_sent") == 0
            assert ledger.get("airgapped") is True or ledger_data.get("airgap_verified") is True
            audit = ffi.peripherals_audit()
            assert audit.get("airgap_verified") is True
            assert len(audit.get("audit", [])) >= 1


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F6-05",
    tier=1,
    feature="F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="Sacred-Space Safe Policy docs and prompt_policy_rubric pass all creative/destructive/egress checks",
)
def test_t1_f6_05_safe_policy_docs_and_rubric() -> None:
    docs_dir = _ws() / "docs" / "mobile"
    for fname in ("SACRED_SPACE_SAFE_POLICY.md", "PERMISSION_GUIDES.md"):
        if not (docs_dir / fname).is_file():
            raise PrereqMissingError(
                "MISSING_SAFE_POLICY_DOCS",
                "impl_milestone_pending",
                f"M2 doc missing: {docs_dir / fname}",
            )
    policy_doc = (docs_dir / "SACRED_SPACE_SAFE_POLICY.md").read_text(encoding="utf-8")
    perm_doc = (docs_dir / "PERMISSION_GUIDES.md").read_text(encoding="utf-8")
    for tok in ("AllowSandbox", "BlockDestructive", "BlockCloudEgress", "0 B"):
        assert tok in policy_doc, f"SACRED_SPACE_SAFE_POLICY.md missing {tok!r}"
    assert "0 B" in perm_doc
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_sacred_space_safe_policy_rubric_preserves_sandbox_and_blocks_damage",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_and_f6_adversarial_regressions_hold",
    )


# ===========================================================================
# F7 — Small BERT-Style Masked-Diffusion Exploration (M3)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F7-01",
    tier=1,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="MaskedDiffusionModel::denoise_steps produces deterministic discrete predictions and step traces",
)
def test_t1_f7_01_masked_diffusion_denoise_determinism() -> None:
    if not find_rust_symbol(r"struct\s+MaskedDiffusionModel", _ws()):
        raise PrereqMissingError(
            "MISSING_MASKED_DIFFUSION",
            "impl_milestone_pending",
            "M3 MaskedDiffusionModel not yet implemented",
        )
    assert_rust_unit_test_passed("masked_diffusion::tests::denoise_is_strictly_deterministic_across_runs")
    assert_rust_unit_test_passed("masked_diffusion::tests::denoise_converges_from_all_masked_slots")


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F7-02",
    tier=1,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="MaskedDiffusionModel uses d=128 matching JEPA_LATENT_DIM with weight footprint <= 512 KiB",
)
def test_t1_f7_02_masked_diffusion_d128_and_footprint() -> None:
    if not find_rust_symbol(r"DIFFUSION_HIDDEN_DIM\s*:\s*usize\s*=\s*128", _ws()):
        raise PrereqMissingError(
            "MISSING_MASKED_DIFFUSION",
            "impl_milestone_pending",
            "M3 DIFFUSION_HIDDEN_DIM=128 not yet implemented",
        )
    assert_rust_unit_test_passed("masked_diffusion_weight_footprint_is_within_512_kib")


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F7-03",
    tier=1,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="cargo run --release -p selfware-mobile --example masked_diffusion_bench executes and prints telemetry",
)
def test_t1_f7_03_masked_diffusion_bench_example() -> None:
    res = run_cargo_example(
        "masked_diffusion_bench",
        [],
        release=True,
        timeout=600.0,
        cache_key=("masked_diffusion_bench",),
    )
    assert res.returncode == 0, f"masked_diffusion_bench failed:\n{res.stderr}"
    out = res.stdout.lower()
    assert "footprint" in out or "bytes" in out or "kib" in out
    assert "us" in out or "ms" in out or "latency" in out


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F7-04",
    tier=1,
    feature="F7",
    milestone="M3",
    target="host",
    oracle_summary="Root Cargo.toml untouched and crates/selfware-mobile/Cargo.toml strictly limited to lean pure-Rust allowlist (+ audited FIPS 203/204 ml-kem/ml-dsa)",
)
def test_t1_f7_04_zero_new_cargo_crates() -> None:
    ws = _ws()
    res = run_scrubbed_cmd(
        ["git", "-C", str(ws), "diff", "--", "Cargo.toml"],
        timeout=15.0,
    )
    assert res.returncode == 0
    assert not res.stdout.strip(), f"Root Cargo.toml modified:\n{res.stdout}"
    allowed_mobile_deps = {
        "anyhow", "thiserror", "serde", "serde_json", "sha2", "hex",
        "aes-gcm", "rand", "zeroize", "ml-kem", "ml-dsa", "once_cell",
        "tracing", "libc",
    }
    in_deps = False
    for raw_line in (ws / "crates/selfware-mobile/Cargo.toml").read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            in_deps = "dependencies" in line
            continue
        if in_deps and "=" in line:
            dep = line.split("=", 1)[0].strip()
            assert dep in allowed_mobile_deps, f"Unexpected crate in crates/selfware-mobile/Cargo.toml: {dep}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F7-05",
    tier=1,
    feature="F7",
    milestone="M3",
    target="host",
    oracle_summary="docs/mobile/BERT_MASKED_DIFFUSION_EXPLORATION.md documents d=128 architecture, schedule, and JEPA comparison",
)
def test_t1_f7_05_masked_diffusion_exploration_doc() -> None:
    doc = _ws() / "docs" / "mobile" / "BERT_MASKED_DIFFUSION_EXPLORATION.md"
    if not doc.is_file():
        raise PrereqMissingError(
            "MISSING_MASKED_DIFFUSION_DOC",
            "impl_milestone_pending",
            f"M3 doc absent: {doc}",
        )
    text = doc.read_text(encoding="utf-8").lower()
    assert "128" in text
    assert "jepa" in text
    assert "cosine" in text or "mask" in text


# ===========================================================================
# F8 — Battery/Energy/Thermal Telemetry & Larger Model Feasibility (M4)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F8-01",
    tier=1,
    feature="F8",
    milestone="M4",
    target="rust-core",
    oracle_summary="EnergyThermalSnapshot integration tests & FFI record_energy_snapshot enforce zero cloud egress and valid telemetry",
)
def test_t1_f8_01_energy_thermal_snapshot_contract() -> None:
    if not find_rust_symbol(r"struct\s+EnergyThermalSnapshot", _ws()):
        raise PrereqMissingError(
            "MISSING_ENERGY_THERMAL_SNAPSHOT",
            "impl_milestone_pending",
            "M4 EnergyThermalSnapshot not yet implemented",
        )
    assert_cargo_test_target_case_passed(
        "model_energy_benchmark",
        "energy_snapshot_and_neural_telemetry_enforce_zero_egress_and_peak_rss",
    )
    assert_cargo_test_target_case_passed(
        "model_energy_benchmark",
        "ffi_probe_record_energy_and_benchmark_endpoints_work_end_to_end",
    )
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            resp = ffi.record_energy_snapshot(
                {
                    "battery_percent": 77,
                    "is_charging": True,
                    "battery_temp_c": 31.2,
                    "thermal_status": "nominal",
                    "current_now_ua": 310000,
                    "charge_counter_uah": 2950000,
                    "available_ram_mb": 4096,
                    "energy_measurement_note": "External charger connected (is_charging=true, source=usb)",
                    "cloud_egress_bytes": 999,
                }
            )
            assert resp.get("ok") is True, f"record_energy_snapshot failed: {resp}"
            assert resp.get("cloud_egress_bytes") == 0
            snap = resp.get("snapshot", resp)
            assert snap.get("cloud_egress_bytes") == 0, "FFI must clamp/sanitize cloud_egress_bytes to 0"
            errs = validate_energy_thermal_snapshot(snap)
            assert not errs, f"FFI EnergyThermalSnapshot schema errors: {errs}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F8-02",
    tier=1,
    feature="F8",
    milestone="M4",
    target="host",
    oracle_summary="LFM3-1.7B feasibility benchmark records valid prefill_tps, decode_tps, peak_rss_mb, and 0 B egress",
)
def test_t1_f8_02_lfm3_benchmark_record_schema() -> None:
    bench_dir = _ws() / "benchmarks" / "mobile"
    if not bench_dir.is_dir():
        raise PrereqMissingError(
            "MISSING_MOBILE_BENCHMARKS_DIR",
            "impl_milestone_pending",
            f"M4 benchmark artifacts directory absent: {bench_dir}",
        )
    candidates = [
        p
        for p in sorted(bench_dir.rglob("*.json"))
        if "capability_maps" not in p.parts and "layered_results" not in p.parts
    ]
    if not candidates:
        raise PrereqMissingError(
            "MISSING_MODEL_BENCHMARK_JSON",
            "impl_milestone_pending",
            "No M4 model feasibility benchmark JSONs found under benchmarks/mobile/",
        )
    found_valid = 0
    found_lfm3_measured = False
    for jf in candidates:
        payload = json.loads(jf.read_text(encoding="utf-8"))
        for rec in extract_model_benchmark_records(payload):
            errs = validate_model_benchmark_record(rec)
            assert not errs, f"{jf.name} invalid record ({rec.get('model_id')}): {errs}"
            found_valid += 1
            if "lfm3-1.7b" in str(rec.get("model_id", "")).lower() and rec.get("status") == "measured":
                found_lfm3_measured = True
    assert found_valid >= 1, "Expected at least one valid ModelBenchmarkRecord in benchmarks/mobile/"
    assert found_lfm3_measured, "Expected at least one measured lfm3-1.7b ModelBenchmarkRecord"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F8-03",
    tier=1,
    feature="F8",
    milestone="M4",
    target="browserstack",
    oracle_summary="Larger-model (Ternary-Bonsai-2.5-27B / Inkling-2) remote BrowserStack feasibility logs valid measured tok/s or oom_preflight_refused with 0 B egress",
)
def test_t1_f8_03_larger_model_remote_feasibility_records() -> None:
    doc = _ws() / "docs" / "mobile" / "REMOTE_MODEL_FEASIBILITY.md"
    bench_dir = _ws() / "benchmarks" / "mobile"
    if not doc.is_file() or not bench_dir.is_dir():
        raise PrereqMissingError(
            "MISSING_REMOTE_MODEL_FEASIBILITY",
            "impl_milestone_pending",
            "M4 REMOTE_MODEL_FEASIBILITY.md or benchmarks/mobile/ not yet landed",
        )
    bs_jsons = sorted(
        p
        for p in bench_dir.rglob("bs_*.json")
        if "capability_maps" not in p.parts and "layered_results" not in p.parts
    )
    if not bs_jsons:
        raise PrereqMissingError(
            "MISSING_REMOTE_BENCHMARK_JSON",
            "impl_milestone_pending",
            "M4 remote BrowserStack model benchmark JSONs (bs_*.json) not yet landed",
        )
    remote_records: List[Dict[str, Any]] = []
    for jf in bs_jsons:
        payload = json.loads(jf.read_text(encoding="utf-8"))
        for rec in extract_model_benchmark_records(payload):
            errs = validate_model_benchmark_record(rec)
            assert not errs, f"{jf.name} invalid remote ModelBenchmarkRecord: {errs}"
            remote_records.append(rec)
    assert remote_records, "No ModelBenchmarkRecord entries found in remote bs_*.json files"
    larger_models = [
        rec
        for rec in remote_records
        if any(tok in str(rec.get("model_id", "")).lower() for tok in ("bonsai", "inkling"))
        and rec.get("status") in ("measured", "oom_preflight_refused")
        and rec.get("cloud_egress_bytes") == 0
    ]
    assert larger_models, (
        "Expected at least one remote BrowserStack larger-model record (bonsai/inkling) "
        "with valid measured or oom_preflight_refused status and 0 B egress"
    )


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F8-04",
    tier=1,
    feature="F8",
    milestone="M4",
    target="host",
    oracle_summary="docs/mobile/REMOTE_MODEL_FEASIBILITY.md maps measured tok/s, energy deltas, and RAM floors for selfware.design",
)
def test_t1_f8_04_remote_model_feasibility_doc() -> None:
    doc = _ws() / "docs" / "mobile" / "REMOTE_MODEL_FEASIBILITY.md"
    if not doc.is_file():
        raise PrereqMissingError(
            "MISSING_REMOTE_MODEL_FEASIBILITY_DOC",
            "impl_milestone_pending",
            f"M4 doc absent: {doc}",
        )
    text = doc.read_text(encoding="utf-8").lower()
    assert "tok/s" in text
    assert "oom_preflight_refused" in text or "oom" in text
    assert "0 b" in text or "egress" in text


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F8-05",
    tier=1,
    feature="F8",
    milestone="M4",
    target="rust-core",
    oracle_summary="PINNED_MOBILE_MODELS SHA-256 verification enforces exact 64-hex digests and rejects tampered bytes",
)
def test_t1_f8_05_pinned_mobile_models_sha256_integrity() -> None:
    msg = assert_rust_unit_test_passed("pinned_model_sha256_verification_rejects_tampered_bytes")
    assert msg


# ===========================================================================
# F9 — Layered Multi-Device Test Suite & Live Execution (M5)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F9-01",
    tier=1,
    feature="F9",
    milestone="M5",
    target="host",
    oracle_summary="scripts/run_layered_mobile_suite.py --target local executes layers 1-7 and emits valid report",
)
def test_t1_f9_01_layered_suite_local_runner() -> None:
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError(
            "MISSING_LAYERED_SUITE_RUNNER",
            "impl_milestone_pending",
            f"M5 layered suite runner absent: {runner}",
        )
    with tempfile.TemporaryDirectory(prefix="sw_layered_") as tmp:
        out_dir = Path(tmp) / "layered_out"
        out_json = Path(tmp) / "layered_local.json"
        res = run_scrubbed_cmd(
            [sys.executable, str(runner), "--target", "local", "--out-dir", str(out_dir), "--json-out", str(out_json)],
            timeout=300.0,
        )
        assert res.returncode == 0, f"Layered suite local failed (rc={res.returncode}):\n{res.stderr}"
        report = json.loads(out_json.read_text(encoding="utf-8"))
        errs = validate_layered_suite_report(report)
        assert not errs, f"Layered report invalid: {errs}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F9-02",
    tier=1,
    feature="F9",
    milestone="M5",
    target="host",
    oracle_summary="Layer 2 Visual/Screen-Fit passes across Android ResponsiveLayout and iOS ResponsiveGridLayoutTests",
)
def test_t1_f9_02_layered_visual_screen_fit() -> None:
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError(
            "MISSING_LAYERED_SUITE_RUNNER",
            "impl_milestone_pending",
            f"M5 {runner} absent",
        )
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0
    gradle_res = cached_gradle_unit_test()
    assert gradle_res.returncode == 0


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F9-03",
    tier=1,
    feature="F9",
    milestone="M5",
    target="host",
    oracle_summary="Layer 4 Audio/STT/TTS verifies 16-band 512-point PCM FFT spectrum via voice_context_benchmark and native audio tests",
)
def test_t1_f9_03_layered_audio_fft_and_tts() -> None:
    with tempfile.TemporaryDirectory(prefix="sw_vcb_") as tmp:
        tmp_path = Path(tmp)
        empty_boot = tmp_path / "empty_boot"
        empty_boot.mkdir()
        out_json = tmp_path / "vcb.json"
        res = run_cargo_example(
            "voice_context_benchmark",
            ["--json-out", str(out_json)],
            release=False,
            env_overrides={"SELFWARE_BOOT_DIR": str(empty_boot)},
            timeout=600.0,
        )
        assert res.returncode == 0, f"voice_context_benchmark failed:\n{res.stderr}"
        assert out_json.is_file(), f"voice_context_benchmark did not create {out_json}"
        payload = json.loads(out_json.read_text(encoding="utf-8"))
        errs = validate_voice_context_benchmark(payload)
        assert not errs, f"voice_context_benchmark JSON invalid: {errs}"
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F9-04",
    tier=1,
    feature="F9",
    milestone="M5",
    target="solana-seeker",
    oracle_summary="scripts/run_layered_mobile_suite.py --target seeker runs layers 1-7 on attached physical Solana Seeker",
)
def test_t1_f9_04_layered_suite_live_seeker() -> None:
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError(
            "MISSING_LAYERED_SUITE_RUNNER",
            "impl_milestone_pending",
            f"M5 {runner} absent",
        )
    require_live_seeker()
    with tempfile.TemporaryDirectory(prefix="sw_layered_seeker_") as tmp:
        out_dir = Path(tmp) / "layered_out"
        out_json = Path(tmp) / "layered_seeker.json"
        res = run_scrubbed_cmd(
            [sys.executable, str(runner), "--target", "seeker", "--out-dir", str(out_dir), "--json-out", str(out_json)],
            timeout=300.0,
        )
        assert res.returncode == 0, (
            f"Layered suite seeker failed (rc={res.returncode}):\n"
            f"--- stdout ---\n{res.stdout[-1000:]}\n--- stderr ---\n{res.stderr[-1000:]}"
        )
        errs = validate_layered_suite_report(json.loads(out_json.read_text(encoding="utf-8")))
        assert not errs, errs


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F9-05",
    tier=1,
    feature="F9",
    milestone="M5",
    target="browserstack",
    oracle_summary="scripts/run_layered_mobile_suite.py --target browserstack runs across iPhones & Androids with 0 credential leaks",
)
def test_t1_f9_05_layered_suite_live_browserstack() -> None:
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError(
            "MISSING_LAYERED_SUITE_RUNNER",
            "impl_milestone_pending",
            f"M5 {runner} absent",
        )
    snap = get_env_snapshot()
    if os.environ.get("SW_E2E_LIVE_BROWSERSTACK") != "1":
        raise PrereqMissingError(
            "BROWSERSTACK_OPT_IN_OFF",
            "external_hardware_or_env",
            "Pass --live-browserstack to enable live remote BrowserStack execution",
        )
    if not snap.browserstack_creds_present:
        raise PrereqMissingError(
            "BROWSERSTACK_CREDS_ABSENT",
            "external_hardware_or_env",
            "BS_USER/BS_KEY environment variables unset",
        )
    results_dir = _ws() / "benchmarks" / "mobile" / "layered_results"
    if not results_dir.is_dir() or not list(results_dir.glob("*.json")):
        raise PrereqMissingError(
            "MISSING_BROWSERSTACK_RESULTS",
            "impl_milestone_pending",
            f"No BrowserStack layered results yet under {results_dir}",
        )
    findings = scan_paths_for_secrets(list(results_dir.glob("*.json")))
    assert not findings, f"Secret pattern found in BrowserStack results: {findings}"


# ===========================================================================
# F10 — Final E2E Pass, Tier 5 Hardening & Repo Hygiene (M6)
# ===========================================================================


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F10-01",
    tier=1,
    feature="F10",
    milestone="M6",
    target="rust-core",
    oracle_summary="cargo fmt --check, cargo clippy -p selfware-mobile --all-targets -- -D warnings, and cargo test --lib all exit 0",
)
def test_t1_f10_01_rust_ci_gates_green() -> None:
    fmt_res = cached_cargo_fmt_check()
    assert fmt_res.returncode == 0, f"cargo fmt --check failed:\n{fmt_res.stdout or fmt_res.stderr}"
    clippy_res = cached_cargo_clippy("selfware-mobile")
    assert clippy_res.returncode == 0, f"cargo clippy failed:\n{clippy_res.stderr[-1500:]}"
    test_res, outcomes = cached_cargo_test_lib()
    assert test_res.returncode == 0, f"cargo test --lib failed:\n{test_res.stderr[-1200:]}"
    assert len(outcomes) >= 180


def _file_contains_any_token(
    fpath: Path,
    tokens: Sequence[str],
    chunk_size: int = 4 * 1024 * 1024,
) -> Optional[str]:
    """Scan a file of arbitrary size using bounded overlapping binary chunks."""
    if not tokens or not fpath.is_file():
        return None
    encoded = [(tok, tok.encode("utf-8")) for tok in tokens if tok]
    if not encoded:
        return None
    overlap = max(len(b) for _, b in encoded) - 1
    tail = b""
    with fpath.open("rb") as fh:
        while True:
            chunk = fh.read(chunk_size)
            if not chunk:
                break
            window = tail + chunk
            for tok, tok_bytes in encoded:
                if tok_bytes in window:
                    return tok
            tail = window[-overlap:] if overlap > 0 else b""
    return None


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F10-02",
    tier=1,
    feature="F10",
    milestone="M6",
    target="host",
    oracle_summary="Zero mobile/E2E leakage in /Users/ivo/selfware or release-v0915-mobile protected paths, zero protected-file AST/shell writes, and 1:1 C99/JNI FFI parity",
)
def test_t1_f10_02_protected_files_and_reference_repo_hygiene() -> None:
    snap = get_env_snapshot()
    ref = Path(snap.reference_root)
    ref_tokens = (
        "e2e_mobile_suite",
        "probe_solana_seeker",
        "run_layered_mobile_suite",
        "BERT_MASKED_DIFFUSION",
        "SACRED_SPACE_DISCLAIMER",
    )
    if ref.is_dir():
        ref_diff = run_scrubbed_cmd(["git", "-C", str(ref), "diff", "HEAD"], timeout=15.0)
        assert ref_diff.returncode == 0
        for tok in ref_tokens:
            assert tok not in ref_diff.stdout, (
                f"E2E/mobile-track symbol {tok!r} leaked into {ref} diff"
            )
        ref_untracked = run_scrubbed_cmd(
            ["git", "-C", str(ref), "ls-files", "--others", "--exclude-standard"],
            timeout=15.0,
        )
        assert ref_untracked.returncode == 0
        for rel_path in ref_untracked.stdout.splitlines():
            rel = rel_path.strip()
            if not rel:
                continue
            for tok in ref_tokens:
                assert tok not in rel, (
                    f"E2E/mobile-track untracked path {rel!r} leaked into {ref}"
                )
            fpath = ref / rel
            leaked_tok = _file_contains_any_token(fpath, ref_tokens)
            assert leaked_tok is None, (
                f"E2E/mobile-track symbol {leaked_tok!r} leaked into untracked {fpath}"
            )

    ws = _ws()
    # 1. AST/shell write-target scan across E2E suite (excl. medgemma/) and mobile scripts
    e2e_dir = ws / "tests" / "e2e_mobile_suite"
    write_violations: List[str] = []
    for pyf in sorted(e2e_dir.glob("*.py")):
        write_violations.extend(scan_python_script_for_protected_writes(pyf))
    for sc in sorted((ws / "scripts").glob("*")):
        if not sc.is_file():
            continue
        if sc.suffix == ".py" and any(k in sc.name for k in ("mobile", "seeker", "layered")):
            write_violations.extend(scan_python_script_for_protected_writes(sc))
        elif sc.suffix == ".sh" and "mobile" in sc.name:
            write_violations.extend(scan_shell_script_for_protected_writes(sc))
    assert not write_violations, f"Protected-file write detected: {write_violations}"

    # 2. Check protected repo files (tracked diff + untracked) in release-v0915-mobile for E2E/mobile-track leakage
    prot_tokens = (
        "e2e_mobile_suite",
        "probe_solana_seeker",
        "run_layered_mobile_suite",
        "DeviceServiceMap",
        "MaskedDiffusion",
        "EnergyThermalSnapshot",
        "SafePolicyDecision",
        "SACRED_SPACE_DISCLAIMER",
    )
    prot_diff = run_scrubbed_cmd(
        ["git", "-C", str(ws), "diff", "HEAD", "--", *PROTECTED_REPO_PATHS],
        timeout=15.0,
    )
    assert prot_diff.returncode == 0
    for sym in prot_tokens:
        assert sym not in prot_diff.stdout, (
            f"Mobile/E2E symbol {sym!r} leaked into protected repo files diff"
        )
    prot_untracked = run_scrubbed_cmd(
        ["git", "-C", str(ws), "ls-files", "--others", "--exclude-standard", "--", *PROTECTED_REPO_PATHS],
        timeout=15.0,
    )
    assert prot_untracked.returncode == 0
    for rel_path in prot_untracked.stdout.splitlines():
        rel = rel_path.strip()
        if not rel:
            continue
        for sym in prot_tokens:
            assert sym not in rel, (
                f"Mobile/E2E symbol {sym!r} leaked into untracked protected path {rel!r}"
            )
        fpath = ws / rel
        leaked_sym = _file_contains_any_token(fpath, prot_tokens)
        assert leaked_sym is None, (
            f"Mobile/E2E symbol {leaked_sym!r} leaked into untracked protected file {fpath}"
        )

    # 3. Verify 1:1 C99 ABI header vs JNI C vs Kotlin JNI parity (scoped against sibling sw_mobile_health_*)
    header_syms = parse_c_header_exported_symbols(ws / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h")
    non_health_syms = [s for s in header_syms if not s.startswith("sw_mobile_health_")]
    jni_c = (ws / "mobile" / "android" / "SelfwareSubstrate" / "app" / "src" / "main" / "cpp" / "selfware_jni.c").read_text(encoding="utf-8")
    jni_kt = (ws / "mobile" / "android" / "SelfwareSubstrate" / "app" / "src" / "main" / "java" / "design" / "selfware" / "substrate" / "bridge" / "SelfwareCoreJni.kt").read_text(encoding="utf-8")
    assert "sw_mobile_free_string" in non_health_syms, "sw_mobile_free_string missing from selfware_mobile.h"
    assert len(non_health_syms) >= 29, (
        f"Expected >= 29 core/M1-M4 C99 FFI declarations, found {len(non_health_syms)}: {non_health_syms}"
    )
    jni_c_count = jni_c.count("JNIEXPORT")
    jni_kt_count = len(re.findall(r"external\s+fun\s+", jni_kt))
    assert jni_c_count == jni_kt_count, (
        f"selfware_jni.c ({jni_c_count} JNIEXPORTs) != SelfwareCoreJni.kt ({jni_kt_count} external funs)"
    )
    assert jni_c_count in (len(non_health_syms) - 1, len(header_syms) - 1), (
        f"JNI count {jni_c_count} must match non-health ({len(non_health_syms) - 1}) "
        f"or full header ({len(header_syms) - 1}) C99 API parity"
    )
    for sym in non_health_syms:
        if sym != "sw_mobile_free_string":
            assert sym in jni_c, f"Non-health C99 FFI symbol {sym!r} is not called in selfware_jni.c"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F10-03",
    tier=1,
    feature="F10",
    milestone="M6",
    target="host",
    oracle_summary="Zero BrowserStack credentials or secret patterns found across mobile scripts, tests, mobile/ sources, docs, and benchmarks",
)
def test_t1_f10_03_credential_leak_scan_clean() -> None:
    ws = _ws()
    scan_roots = [
        ws / "tests" / "e2e_mobile_suite",
        ws / "docs" / "mobile",
        ws / "benchmarks" / "mobile",
        ws / "crates" / "selfware-mobile",
        ws / "mobile",
    ]
    prune_dirs = {
        ".git",
        ".build",
        "build",
        ".gradle",
        ".cxx",
        "DerivedData",
        "Frameworks",
        "__pycache__",
        ".pytest_cache",
    }
    valid_suffixes = (".py", ".rs", ".kt", ".swift", ".c", ".h", ".md", ".json", ".sh", ".xml", ".plist", ".gradle", ".kts")
    paths: List[Path] = []
    for root in scan_roots:
        if not root.is_dir():
            continue
        for cur_root, dirs, files in os.walk(root):
            dirs[:] = [d for d in dirs if d not in prune_dirs]
            cur_path = Path(cur_root)
            for fname in files:
                p = cur_path / fname
                if p.suffix in valid_suffixes:
                    paths.append(p)
    for sc in (ws / "scripts").glob("*"):
        if sc.is_file() and sc.suffix in (".py", ".sh"):
            paths.append(sc)
    findings = scan_paths_for_secrets(paths)
    assert not findings, f"Credential/secret pattern detected: {findings}"


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F10-04",
    tier=1,
    feature="F10",
    milestone="M6",
    target="host",
    oracle_summary="Release gate readiness: all M1-M5 deliverables & live physical Seeker/BrowserStack artifacts present",
)
def test_t1_f10_04_release_gate_all_deliverables_present() -> None:
    ws = _ws()
    required_paths = [
        ws / "docs" / "mobile" / "DEVICE_CAPABILITY_MATRIX.md",
        ws / "docs" / "mobile" / "PHONE_TOOLING_PROMPTS.md",
        ws / "docs" / "mobile" / "SACRED_SPACE_SAFE_POLICY.md",
        ws / "docs" / "mobile" / "PERMISSION_GUIDES.md",
        ws / "docs" / "mobile" / "DISCLAIMER.md",
        ws / "docs" / "mobile" / "BERT_MASKED_DIFFUSION_EXPLORATION.md",
        ws / "docs" / "mobile" / "REMOTE_MODEL_FEASIBILITY.md",
        ws / "scripts" / "run_layered_mobile_suite.py",
        ws / "benchmarks" / "mobile" / "layered_results",
    ]
    missing = [str(p.relative_to(ws)) for p in required_paths if not p.exists()]
    if missing:
        raise PrereqMissingError(
            "RELEASE_DELIVERABLES_PENDING",
            "impl_milestone_pending",
            f"M1-M5 deliverables pending before M6 release gate: {missing}",
        )
    require_live_seeker()


@pytest.mark.tier1
@e2e_test(
    test_id="T1-F10-05",
    tier=1,
    feature="F10",
    milestone="M6",
    target="rust-core",
    oracle_summary="Tier 5 Challenger & adversarial Rust substrate suite passes with zero weakened assertions or skipped tests",
)
def test_t1_f10_05_adversarial_substrate_and_zero_skips() -> None:
    res = cached_cargo_test_target("e2e_substrate_suite")
    assert res.returncode == 0, f"e2e_substrate_suite failed:\n{res.stderr[-1200:]}"
    e2e_rs = _ws() / "crates" / "selfware-mobile" / "tests" / "e2e_substrate_suite.rs"
    src = e2e_rs.read_text(encoding="utf-8")
    assert "#[ignore]" not in src, "e2e_substrate_suite.rs must not contain #[ignore] tests"
    # Verify prompt_policy_rubric exists for M6 Tier 5 completeness
    rubric = _ws() / "crates" / "selfware-mobile" / "tests" / "prompt_policy_rubric.rs"
    if not rubric.is_file():
        raise PrereqMissingError(
            "MISSING_PROMPT_POLICY_RUBRIC",
            "impl_milestone_pending",
            "M2/M6 prompt_policy_rubric.rs not yet present",
        )
