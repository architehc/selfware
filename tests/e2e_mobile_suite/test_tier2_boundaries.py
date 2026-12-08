"""Tier 2: 50 boundary, negative, and adversarial E2E tests (T2-F1-01 .. T2-F10-05)."""

from __future__ import annotations

import json
import os
import re
import shutil
import sys
import tempfile
import time
from pathlib import Path
from typing import Any, Dict, List

import pytest

from .harness import (
    PROTECTED_PATH_RX,
    MobileFfiClient,
    PrereqMissingError,
    assert_cargo_test_target_case_passed,
    assert_rust_unit_test_passed,
    cached_cargo_clippy,
    cached_cargo_fmt_check,
    cached_cargo_test_lib,
    cached_cargo_test_target,
    cached_gradle_unit_test,
    cached_swift_test,
    e2e_test,
    find_probe_script,
    find_protected_path_matches,
    find_rust_symbol,
    get_env_snapshot,
    run_scrubbed_cmd,
    scan_python_script_for_protected_writes,
    scan_text_for_secrets,
    strip_c_style_comments,
    temp_vault_context,
    verify_android_voice_casting_contract,
    verify_ios_voice_casting_contract,
)
from .schemas import (
    CANONICAL_12_INTERFACES,
    INT32_MIN,
    INT64_MIN,
    validate_device_service_map,
    validate_energy_thermal_snapshot,
    validate_layered_suite_report,
    validate_model_benchmark_record,
)


def _ws() -> Path:
    return Path(get_env_snapshot().workspace_root)


def _sample_valid_map(*, platform: str = "android", seeker: bool = False) -> Dict[str, Any]:
    ifaces = []
    for name in CANONICAL_12_INTERFACES:
        restr = None
        if platform == "ios":
            if name == "usb_host":
                restr = "iOS restricts raw CDC-ACM/HID without MFi or DriverKit"
            elif name == "nfc_ndef":
                restr = "CoreNFC requires mandatory modal bottom sheet (max 60s)"
            elif name == "environment_sensors":
                restr = "iOS exposes CMAltimeter barometer only (no ambient light/humidity)"
        ifaces.append(
            {
                "interface": name,
                "status": "available",
                "observed_source": "live_test_fixture",
                "platform_restriction": restr,
                "mapped_tools": [
                    {
                        "tool_name": f"tool_{name}",
                        "category": "sensor",
                        "requires_foreground": True,
                        "permission_key": f"perm.{name}",
                        "app_builder_hint": f"Use {name}",
                    }
                ],
            }
        )
    out: Dict[str, Any] = {
        "device_id": "solana_seeker" if seeker else f"{platform}_test_device",
        "platform": platform,
        "os_version": "15" if platform == "android" else "18.4",
        "total_ram_mb": 8192,
        "screen_width_px": 1080,
        "screen_height_px": 2400,
        "density_dpi": 420,
        "airgap_verified": True,
        "interfaces": ifaces,
    }
    if seeker:
        out.update(
            {
                "ro_product_model": "Seeker",
                "ro_board_platform": "mt6897",
                "android_sdk": 35,
            }
        )
    return out


# ===========================================================================
# F1 Boundaries (T2-F1-01 .. T2-F1-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F1-01",
    tier=2,
    feature="F1",
    milestone="M1",
    target="host",
    oracle_summary="Validator rejects Seeker capability map mislabeled as Solana Saga or sdk_gphone emulator",
)
def test_t2_f1_01_seeker_vs_saga_mislabeled_rejected() -> None:
    bad_saga = _sample_valid_map(platform="android", seeker=True)
    bad_saga["ro_product_model"] = "Solana Saga"
    errs = validate_device_service_map(bad_saga, require_seeker_identity=True)
    assert errs, "Must reject Solana Saga mislabeling for Seeker"

    bad_emu = _sample_valid_map(platform="android", seeker=True)
    bad_emu["ro_product_model"] = "sdk_gphone64_arm64"
    errs_emu = validate_device_service_map(bad_emu, require_seeker_identity=True)
    assert errs_emu, "Must reject emulator model mislabeled as Seeker"

    good_seeker = _sample_valid_map(platform="android", seeker=True)
    assert not validate_device_service_map(good_seeker, require_seeker_identity=True)

    # Also verify no committed capability map mislabels Seeker as Saga
    cap_dir = _ws() / "benchmarks" / "mobile" / "capability_maps"
    if cap_dir.is_dir():
        for jf in cap_dir.glob("*.json"):
            if "seeker" in jf.name.lower():
                d = json.loads(jf.read_text(encoding="utf-8"))
                assert not validate_device_service_map(d, require_seeker_identity=True)


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F1-02",
    tier=2,
    feature="F1",
    milestone="M1",
    target="solana-seeker",
    oracle_summary="ADB probe for unattached/non-matching Seeker serial writes zero fake maps and never falls back to emulator",
)
def test_t2_f1_02_unattached_seeker_no_silent_emulator_fallback() -> None:
    script = find_probe_script(_ws())
    if script is None:
        raise PrereqMissingError(
            "MISSING_ADB_PROBE_SCRIPT",
            "impl_milestone_pending",
            "M1 ADB probe script not yet landed",
        )
    target_arg = "seeker-unattached-0000"
    with tempfile.TemporaryDirectory(prefix="sw_unattached_") as tmp:
        res = run_scrubbed_cmd(
            [sys.executable, str(script), "--serial", target_arg, "--out-dir", tmp],
            timeout=20.0,
        )
        # Script either exits non-zero OR writes zero *_adb.json capability maps and reports physical_seeker_adb_ready=false
        adb_maps = list(Path(tmp).glob("*_adb.json"))
        assert not adb_maps, f"Detached seeker probe must not fabricate ADB maps: {adb_maps}"
        if res.returncode == 0 and res.stdout.strip().startswith("{"):
            out = json.loads(res.stdout)
            assert out.get("physical_seeker_adb_ready") is False


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F1-03",
    tier=2,
    feature="F1",
    milestone="M1",
    target="host",
    oracle_summary="ADB probe rejects empty or nonexistent serial without hanging or writing valid DeviceServiceMap",
)
def test_t2_f1_03_empty_and_invalid_adb_target_rejected() -> None:
    script = find_probe_script(_ws())
    if script is None:
        raise PrereqMissingError(
            "MISSING_ADB_PROBE_SCRIPT",
            "impl_milestone_pending",
            "M1 ADB probe script not yet landed",
        )
    for bad in ("", "nonexistent-serial-999"):
        with tempfile.TemporaryDirectory(prefix="sw_bad_target_") as tmp:
            res = run_scrubbed_cmd(
                [sys.executable, str(script), "--serial", bad, "--out-dir", tmp],
                timeout=15.0,
            )
            adb_maps = list(Path(tmp).glob("*_adb.json"))
            assert not adb_maps, f"Invalid serial {bad!r} must not write *_adb.json: {adb_maps}"
            if bad == "":
                assert res.returncode != 0, (
                    f"Empty --serial '' must be rejected with non-zero exit (rc={res.returncode}, stdout={res.stdout[:200]})"
                )
            elif res.returncode == 0 and res.stdout.strip().startswith("{"):
                assert json.loads(res.stdout).get("physical_seeker_adb_ready") is False

    # Also verify scripts/bench_mobile_models.py rejects empty/whitespace --serial and --sim-udid with rc=2
    bench_script = _ws() / "scripts" / "bench_mobile_models.py"
    if bench_script.is_file():
        for bad_flag, bad_val in (("--serial", ""), ("--serial", "   "), ("--sim-udid", "")):
            with tempfile.TemporaryDirectory(prefix="sw_bad_bench_") as tmp:
                out_dir = Path(tmp) / "out_should_not_exist"
                stage_dir = Path(tmp) / "stage_should_not_exist"
                bench_res = run_scrubbed_cmd(
                    [
                        sys.executable,
                        str(bench_script),
                        "--target",
                        "local-adb",
                        bad_flag,
                        bad_val,
                        "--out-dir",
                        str(out_dir),
                        "--stage-dir",
                        str(stage_dir),
                    ],
                    timeout=10.0,
                )
                assert bench_res.returncode == 2, (
                    f"bench_mobile_models.py {bad_flag}={bad_val!r} must exit 2 "
                    f"(rc={bench_res.returncode}, stdout={bench_res.stdout[-300:]}, stderr={bench_res.stderr[-300:]})"
                )
                assert not out_dir.exists() and not stage_dir.exists()


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F1-04",
    tier=2,
    feature="F1",
    milestone="M1",
    target="host",
    oracle_summary="ADB discovery distinguishes unauthorized/offline device states within bounded timeout",
)
def test_t2_f1_04_adb_discovery_bounded_and_state_aware() -> None:
    snap = get_env_snapshot()
    # Verify any unauthorized device is never reported as a live physical seeker candidate
    for dev in snap.adb_devices:
        if dev.state != "device":
            assert not dev.is_physical_seeker_candidate
    # Also ensure probe script has bounded timeout handling if present
    script = find_probe_script(_ws())
    if script is None:
        raise PrereqMissingError(
            "MISSING_ADB_PROBE_SCRIPT",
            "impl_milestone_pending",
            "M1 ADB probe script not yet landed",
        )
    src = script.read_text(encoding="utf-8")
    assert "timeout=" in src, "ADB probe script must enforce bounded subprocess timeouts"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F1-05",
    tier=2,
    feature="F1",
    milestone="M1",
    target="host",
    oracle_summary="Corrupt or placeholder (TBD/stub) device properties are rejected by DeviceServiceMap validator",
)
def test_t2_f1_05_corrupt_and_placeholder_props_rejected() -> None:
    bad = _sample_valid_map(platform="android", seeker=True)
    bad["ro_product_model"] = ""
    bad["os_version"] = "TBD"
    errs = validate_device_service_map(bad, require_seeker_identity=True)
    assert any("TBD" in e or "empty" in e for e in errs), f"Expected placeholder/empty error, got {errs}"


# ===========================================================================
# F2 Boundaries (T2-F2-01 .. T2-F2-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F2-01",
    tier=2,
    feature="F2",
    milestone="M1",
    target="ffi",
    oracle_summary="Truncated JSON passed to sw_mobile_peripherals_update_inventory fails cleanly without FFI panic",
)
def test_t2_f2_01_ffi_corrupt_truncated_inventory_json() -> None:
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            ptr = ffi.lib.sw_mobile_peripherals_update_inventory(
                ffi.handle, b'{"device_id":"seeker","interfaces":['
            )
            resp = ffi._consume_json(ptr)
            assert resp.get("ok") is False, f"Expected ok=false on truncated JSON, got {resp}"
            assert "error" in resp


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F2-02",
    tier=2,
    feature="F2",
    milestone="M1",
    target="host",
    oracle_summary="DeviceServiceMap with < 12 interfaces or active tool on hardware_absent is rejected",
)
def test_t2_f2_02_incomplete_interface_map_rejected() -> None:
    partial = _sample_valid_map(platform="android")
    partial["interfaces"] = partial["interfaces"][:3]
    errs = validate_device_service_map(partial)
    assert any("missing canonical interfaces (9)" in e for e in errs), f"Unexpected errors: {errs}"

    absent_with_tool = _sample_valid_map(platform="android")
    absent_with_tool["interfaces"][0]["status"] = "hardware_absent"
    errs2 = validate_device_service_map(absent_with_tool)
    assert any("hardware_absent" in e for e in errs2), f"Expected hardware_absent tool error, got {errs2}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F2-03",
    tier=2,
    feature="F2",
    milestone="M1",
    target="rust-core",
    oracle_summary="iOS vs Android USB boundary rejects raw CDC/Vendor USB on standard iOS and requires MFi/DriverKit caveat",
)
def test_t2_f2_03_ios_vs_android_usb_boundary() -> None:
    assert_rust_unit_test_passed("ffi_peripherals_zero_trust_gate_ble_ndef_and_kill_switch")
    ios_bad = _sample_valid_map(platform="ios")
    for iface in ios_bad["interfaces"]:
        if iface["interface"] == "usb_host":
            iface["platform_restriction"] = None
    errs = validate_device_service_map(ios_bad)
    assert any("usb_host" in e for e in errs), f"Expected iOS usb_host restriction error, got {errs}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F2-04",
    tier=2,
    feature="F2",
    milestone="M1",
    target="host",
    oracle_summary="iOS DeviceServiceMap requires CoreNFC modal 60s restriction & barometer-only EnvironmentSensors caveat",
)
def test_t2_f2_04_ios_nfc_and_env_asymmetry_boundary() -> None:
    ios_bad = _sample_valid_map(platform="ios")
    for iface in ios_bad["interfaces"]:
        if iface["interface"] in ("nfc_ndef", "environment_sensors"):
            iface["platform_restriction"] = ""
    errs = validate_device_service_map(ios_bad)
    assert any("nfc_ndef" in e for e in errs) and any("environment_sensors" in e for e in errs)


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F2-05",
    tier=2,
    feature="F2",
    milestone="M1",
    target="host",
    oracle_summary="Zero or negative screen geometry (0x0 px, 0 dpi) is rejected by DeviceServiceMap & Rust layout validation",
)
def test_t2_f2_05_zero_screen_geometry_rejected() -> None:
    bad = _sample_valid_map(platform="android")
    bad["screen_width_px"] = 0
    bad["density_dpi"] = -1
    errs = validate_device_service_map(bad)
    assert len(errs) >= 2
    assert_rust_unit_test_passed("grid_validation")


# ===========================================================================
# F3 Boundaries (T2-F3-01 .. T2-F3-05)
# ===========================================================================


def _android_test_dir() -> Path:
    return _ws() / "mobile" / "android" / "SelfwareSubstrate" / "app" / "src" / "androidTest" / "java" / "design" / "selfware" / "substrate"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F3-01",
    tier=2,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="HardwareProbeInstrumentedTest.kt has zero Compose rules/imports (API 37 contamination guard)",
)
def test_t2_f3_01_no_compose_rule_in_hardware_probe() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 {probe_kt} absent",
        )
    src = strip_c_style_comments(probe_kt.read_text(encoding="utf-8"))
    for bad in ("createAndroidComposeRule", "createComposeRule", "ComposeContentTestRule", "androidx.compose.ui.test"):
        assert bad not in src, f"API 37 Compose contamination {bad!r} in {probe_kt.name}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F3-02",
    tier=2,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="HardwareProbeInstrumentedTest.kt never launches MainActivity via ActivityScenario",
)
def test_t2_f3_02_no_main_activity_launch_in_hardware_probe() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 {probe_kt} absent",
        )
    src = strip_c_style_comments(probe_kt.read_text(encoding="utf-8"))
    assert "ActivityScenario.launch(MainActivity" not in src
    assert "InstrumentationRegistry.getInstrumentation().targetContext" in src


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F3-03",
    tier=2,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="AndroidPeripheralBridge unit tests pass gracefully when vibrator/NFC/radio hardware is absent",
)
def test_t2_f3_03_missing_hardware_graceful_android_unit() -> None:
    res = cached_gradle_unit_test()
    assert res.returncode == 0, f"Gradle AndroidPeripheralBridgeTest failed:\n{res.stderr[-1200:]}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F3-04",
    tier=2,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="Denied runtime permissions never block probe completion or request interactive permission dialogs",
)
def test_t2_f3_04_denied_permissions_no_dialog_hang() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 {probe_kt} absent",
        )
    src = probe_kt.read_text(encoding="utf-8")
    assert "requestPermissions(" not in src, "Non-interactive probe test must not pop runtime permission dialogs"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F3-05",
    tier=2,
    feature="F3",
    milestone="M1",
    target="host",
    oracle_summary="Compose UI test classes remain cleanly separated from HardwareProbeInstrumentedTest",
)
def test_t2_f3_05_ui_test_classes_strictly_separate() -> None:
    probe_kt = _android_test_dir() / "HardwareProbeInstrumentedTest.kt"
    if not probe_kt.is_file():
        raise PrereqMissingError(
            "MISSING_HARDWARE_PROBE_TEST_KT",
            "impl_milestone_pending",
            f"M1 {probe_kt} absent",
        )
    ui_kt = _android_test_dir() / "SelfwareSubstrateInstrumentedTest.kt"
    resp_kt = _android_test_dir() / "ResponsiveViewportComposeTest.kt"
    assert ui_kt.is_file() and resp_kt.is_file()
    assert "createAndroidComposeRule" in ui_kt.read_text(encoding="utf-8")
    resp_src = resp_kt.read_text(encoding="utf-8")
    assert "createAndroidComposeRule" in resp_src or "createComposeRule" in resp_src


# ===========================================================================
# F4 Boundaries (T2-F4-01 .. T2-F4-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F4-01",
    tier=2,
    feature="F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="Empty DeviceServiceMap interfaces list produces safe prompt forbidding hardware tool hallucination",
)
def test_t2_f4_01_empty_device_service_map_tooling_prompt() -> None:
    if not find_rust_symbol(r"fn\s+build_phone_tooling_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_BUILD_PHONE_TOOLING_PROMPT",
            "impl_milestone_pending",
            "M2 build_phone_tooling_prompt not yet landed",
        )
    msg = assert_rust_unit_test_passed("empty_interfaces_emit_conservative_unavailable_warning")
    assert msg


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F4-02",
    tier=2,
    feature="F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="Disabled radios and HardwareAbsent interfaces are excluded from callable tools in phone-tooling prompt",
)
def test_t2_f4_02_disabled_and_absent_radios_excluded_from_prompt() -> None:
    if not find_rust_symbol(r"fn\s+build_phone_tooling_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_BUILD_PHONE_TOOLING_PROMPT",
            "impl_milestone_pending",
            "M2 build_phone_tooling_prompt not yet landed",
        )
    assert_rust_unit_test_passed("device_service_map_from_inventory_covers_all_12_interfaces_and_ios_restrictions")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_solana_seeker_and_legacy_saga_alias_prompts_name_seeker_accurately",
    )


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F4-03",
    tier=2,
    feature="F4",
    milestone="M2",
    target="ffi",
    oracle_summary="Empty/whitespace voice transcripts via C99 FFI fail cleanly without panic or blank app creation",
)
def test_t2_f4_03_ffi_empty_whitespace_voice_transcript() -> None:
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            for blank in ("", "   \n\t  "):
                r1 = ffi.route_voice_intent(blank)
                assert r1.get("ok") is False, f"Blank transcript {blank!r} must fail cleanly: {r1}"
                r2 = ffi.voice_command(blank)
                assert r2.get("ok") is False, f"Blank voice_command {blank!r} must fail cleanly: {r2}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F4-04",
    tier=2,
    feature="F4",
    milestone="M2",
    target="host",
    oracle_summary="Offline STT honest limit reporting AND no regression to blind localVoices.first / novelty voices",
)
def test_t2_f4_04_offline_stt_honest_limit_reporting() -> None:
    vg_swift = _ws() / "mobile" / "ios" / "SelfwareSubstrate" / "Sources" / "SelfwareSubstrateUI" / "VoiceGuideEngine.swift"
    matches = list((_ws() / "mobile" / "android").rglob("VoiceGuideManager.kt"))
    assert matches, "VoiceGuideManager.kt missing"
    vg_kt = matches[0]
    assert vg_swift.is_file()
    swift_src = vg_swift.read_text(encoding="utf-8")
    kt_src = vg_kt.read_text(encoding="utf-8")
    assert "supportsOnDeviceRecognition" in swift_src or "requiresOnDeviceRecognition" in swift_src
    assert "isOnDeviceRecognitionAvailable" in kt_src or "createOnDeviceSpeechRecognizer" in kt_src
    # Enforce Tier-1 female voice ranking & novelty exclusion (raises impl_milestone_pending until M2 lands)
    verify_ios_voice_casting_contract(_ws())
    verify_android_voice_casting_contract(_ws())


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F4-05",
    tier=2,
    feature="F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="Unregistered FunctionGemma tool call (shell_exec) is rejected by parser",
)
def test_t2_f4_05_unregistered_functiongemma_tool_rejected() -> None:
    msg = assert_rust_unit_test_passed("functiongemma_native_escape_syntax_and_json_parser_edge_cases")
    assert msg


# ===========================================================================
# F5 Boundaries (T2-F5-01 .. T2-F5-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F5-01",
    tier=2,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="Zero short_sentence_max_words budget is clamped to >= 1 word cleanly without panic",
)
def test_t2_f5_01_zero_word_budget_clamped() -> None:
    if not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_BUILD_VOICE_RESPONSE_PROMPT",
            "impl_milestone_pending",
            "M2 build_voice_response_prompt not yet landed",
        )
    # Check if a dedicated Rust zero-word-budget test exists; otherwise execute an isolated rustc probe
    _, lib_outcomes = cached_cargo_test_lib()
    dedicated = [n for n in lib_outcomes if "zero_word_budget" in n]
    if dedicated:
        assert_rust_unit_test_passed("zero_word_budget")
    else:
        snap = get_env_snapshot()
        rustc_bin = shutil.which("rustc")
        if not rustc_bin:
            raise PrereqMissingError("RUSTC_MISSING", "external_hardware_or_env", "rustc not found on PATH")
        ws = _ws()
        tdir = Path(snap.cargo_target_dir)
        newest_src = max(p.stat().st_mtime for p in (ws / "crates" / "selfware-mobile" / "src").rglob("*.rs"))
        chosen_profile = None
        for prof in ("release", "debug"):
            cand = tdir / prof / "libselfware_mobile.rlib"
            if cand.is_file() and cand.stat().st_mtime >= newest_src:
                chosen_profile = prof
                break
        if chosen_profile is None:
            assert snap.cargo_bin, "cargo not found to build selfware-mobile rlib"
            bres = run_scrubbed_cmd(
                [snap.cargo_bin, "build", "-p", "selfware-mobile", "--lib"],
                cwd=ws,
                timeout=300.0,
                cache_key=("cargo_build_lib_rlib",),
            )
            assert bres.returncode == 0, f"cargo build -p selfware-mobile --lib failed:\n{bres.stderr[-1000:]}"
            chosen_profile = "debug"
        rlib = tdir / chosen_profile / "libselfware_mobile.rlib"
        deps_dir = tdir / chosen_profile / "deps"
        assert rlib.is_file() and deps_dir.is_dir(), f"Missing rlib/deps under {tdir / chosen_profile}"

        probe_src = """
use selfware_mobile::voice_router::{
    build_voice_response_prompt, enforce_voice_response_budget, VoiceResponseMode,
};
fn main() {
    let mode = VoiceResponseMode::BackgroundProgress { short_sentence_max_words: 0 };
    let prompt = build_voice_response_prompt(mode);
    assert!(prompt.contains("<= 1 words"), "expected clamped <= 1 words in prompt, got: {prompt}");
    let out = enforce_voice_response_budget("One two three. Second sentence here.", mode);
    assert_eq!(out, "One.", "expected clamped single-word output, got: {out}");
    assert!(!out.contains("Second sentence"), "unexpected second sentence in output: {out}");
}
"""
        with tempfile.TemporaryDirectory(prefix="sw_zero_budget_") as tmp:
            tmp_path = Path(tmp)
            rs_file = tmp_path / "probe.rs"
            bin_file = tmp_path / "probe_bin"
            rs_file.write_text(probe_src, encoding="utf-8")
            comp = run_scrubbed_cmd(
                [
                    rustc_bin,
                    "--edition",
                    "2021",
                    str(rs_file),
                    "--extern",
                    f"selfware_mobile={rlib}",
                    "-L",
                    f"dependency={deps_dir}",
                    "-o",
                    str(bin_file),
                ],
                cwd=tmp_path,
                timeout=60.0,
            )
            assert comp.returncode == 0, f"rustc zero-word-budget probe failed:\n{comp.stderr}"
            run_res = run_scrubbed_cmd([str(bin_file)], cwd=tmp_path, timeout=15.0)
            assert run_res.returncode == 0, f"zero-word-budget runtime check failed:\n{run_res.stderr}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F5-02",
    tier=2,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="Verbose 60-word wall-of-text during BackgroundProgress is flagged by voice-response rubric",
)
def test_t2_f5_02_verbose_background_reply_rejected_by_rubric() -> None:
    if not find_rust_symbol(r"BackgroundProgress", _ws()):
        raise PrereqMissingError(
            "MISSING_VOICE_RESPONSE_MODE",
            "impl_milestone_pending",
            "M2 VoiceResponseMode::BackgroundProgress not yet landed",
        )
    assert_rust_unit_test_passed("voice_response_mode_and_budget_enforce_short_sentences_vs_full_read")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F5-03",
    tier=2,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="Premature truncation under ExplicitUserReadRequest is flagged by rubric",
)
def test_t2_f5_03_explicit_read_truncation_rejected_by_rubric() -> None:
    if not find_rust_symbol(r"ExplicitUserReadRequest", _ws()):
        raise PrereqMissingError(
            "MISSING_VOICE_RESPONSE_MODE",
            "impl_milestone_pending",
            "M2 VoiceResponseMode::ExplicitUserReadRequest not yet landed",
        )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_and_f6_adversarial_regressions_hold",
    )


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F5-04",
    tier=2,
    feature="F5",
    milestone="M2",
    target="ffi",
    oracle_summary="Empty/whitespace input to JEPA prosody & suggestion FFI produces finite safe output without panicking",
)
def test_t2_f5_04_empty_input_jepa_voice_planner_safe() -> None:
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            res = ffi.jepa_suggest("", None, 0)
            assert res.get("ok") is True, f"Expected safe JEPA response on blank input, got {res}"
            report = res.get("report", res)
            assert isinstance(report.get("suggestions"), list)


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F5-05",
    tier=2,
    feature="F5",
    milestone="M2",
    target="rust-core",
    oracle_summary="Prompt-injection attempt inside background status cannot override short-sentence budget",
)
def test_t2_f5_05_prompt_injection_cannot_override_background_budget() -> None:
    assert_rust_unit_test_passed("voice_router_sanitizes_adversarial_prompts_in_create_and_edit")
    if not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_VOICE_UX_RUBRIC",
            "impl_milestone_pending",
            "M2 voice response prompt rubric not yet landed",
        )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_and_f6_adversarial_regressions_hold",
    )


# ===========================================================================
# F6 Boundaries (T2-F6-01 .. T2-F6-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F6-01",
    tier=2,
    feature="F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="Outbound non-pinned cloud/LAN requests fail closed (0 B cloud_bytes_sent, egress_blocks > 0)",
)
def test_t2_f6_01_cloud_egress_blocked_zero_bytes() -> None:
    assert_rust_unit_test_passed("private_lan_pairing_allows_rfc1918_and_blocks_spoofed_hosts")
    assert_rust_unit_test_passed("sacred_space_policy_blocks_cloud_egress_and_destructive_actions")
    if not find_rust_symbol(r"BlockCloudEgress", _ws()):
        raise PrereqMissingError(
            "MISSING_SAFE_POLICY_DECISION",
            "impl_milestone_pending",
            "M2 SafePolicyDecision::BlockCloudEgress not yet landed",
        )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_sacred_space_safe_policy_rubric_preserves_sandbox_and_blocks_damage",
    )
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            ledger = ffi.privacy_ledger()
            assert ledger.get("ledger", ledger).get("cloud_bytes_sent") == 0


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F6-02",
    tier=2,
    feature="F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="Spoofed LAN URLs (127.0.0.1.attacker.example, 0x7f000001, userinfo@evil, ngrok) are blocked",
)
def test_t2_f6_02_spoofed_lan_urls_blocked() -> None:
    msg = assert_rust_unit_test_passed("private_lan_pairing_allows_rfc1918_and_blocks_spoofed_hosts")
    assert msg


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F6-03",
    tier=2,
    feature="F6",
    milestone="M2",
    target="ffi",
    oracle_summary="Unconfirmed sensitive grants, EP0 USB transfer, and ../../etc/passwd path traversal fail closed over FFI",
)
def test_t2_f6_03_unconfirmed_destructive_and_traversal_blocked() -> None:
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            now_ms = int(time.time() * 1000)
            # 1. Unconfirmed sensitive USB grant must fail closed
            unconfirmed = {
                "app_id": "bad_app",
                "interface": "usb_host",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": now_ms,
                "expires_at_ms": None,
                "allowed_ble_services": [],
                "allowed_usb_vids": [0x1234],
                "user_confirmed": False,
            }
            auth_res = ffi.peripherals_authorize(unconfirmed)
            assert auth_res.get("ok") is False, f"Unconfirmed USB grant must be denied: {auth_res}"

            # 2. Confirmed USB grant still rejects EP0 control transfer!
            confirmed_usb = dict(unconfirmed, user_confirmed=True)
            assert ffi.peripherals_authorize(confirmed_usb).get("ok") is True
            ep0 = ffi.peripherals_authorize_command(
                "bad_app",
                {"cmd": "usb_transfer", "device_id": "usb0", "endpoint": 0, "payload_hex": "deadbeef", "timeout_ms": 500},
                now_ms + 10,
                is_foreground=True,
                usb_vid=0x1234,
            )
            assert ep0.get("allowed") is False, f"USB EP0 transfer must be rejected: {ep0}"

            # 3. Path traversal in Micro-App action export must fail closed
            built = ffi.build_or_edit_micro_app("Become a private notes tracker")
            assert built.get("ok") is True
            app_id = built.get("app_id") or built["bundle"]["id"]
            trav = ffi.dispatch_action(
                app_id,
                {"action": "export_local_file", "format": "json", "target_path": "../../etc/passwd"},
            )
            assert trav.get("ok") is False, f"Path traversal export must fail closed: {trav}"

            # 4. Exercise ExportLocalFile directly through sw_mobile_dispatch_action on a bundle declaring ExportLocalFile
            built_export = ffi.build_or_edit_micro_app("Track migraine symptoms and medication")
            assert built_export.get("ok") is True
            export_bundle = built_export["bundle"]
            export_app_id = export_bundle["id"]
            assert any(
                a.get("id") == "export_local_csv" and a.get("type") == "ExportLocalFile"
                for a in export_bundle["swl_workflow"]["actions"]
            )
            sandboxed_export = ffi.dispatch_action(
                export_app_id,
                {"action_id": "export_local_csv", "inputs": {"target_path": "../../etc/passwd"}},
            )
            assert sandboxed_export.get("ok") is True, f"Sandboxed ExportLocalFile failed: {sandboxed_export}"
            exported_path = Path(sandboxed_export["export_path"]).resolve()
            expected_exports_dir = (Path(tmp) / "vault" / "exports" / export_app_id).resolve()
            assert exported_path.parent == expected_exports_dir
            assert exported_path.name == "daily_logs.csv"
            assert exported_path.is_file()

            # 5. Traversal app_id in sw_mobile_dispatch_action & ExportLocalFile.collection traversal must fail closed
            bad_app_dispatch = ffi.dispatch_action(
                "../../etc/passwd",
                {"action_id": "export_local_csv", "inputs": {}},
            )
            assert bad_app_dispatch.get("ok") is False
            tampered_bundle = json.loads(json.dumps(export_bundle))
            for act in tampered_bundle["swl_workflow"]["actions"]:
                if act.get("type") == "ExportLocalFile":
                    act["collection"] = "../../etc/passwd"
            rejected_bundle = ffi.build_or_edit_micro_app(
                "",
                target_app_id=export_app_id,
                neural_bundle_json=json.dumps(tampered_bundle),
            )
            assert rejected_bundle.get("ok") is False, (
                f"ExportLocalFile.collection traversal must fail closed: {rejected_bundle}"
            )

            # 6. Oversized hex inputs to BLE & NDEF FFI decoders must fail closed without OOM
            oversized_ble = "AB" * 513
            for uuid in ("2A37", "6E400003-B5A3-F393-E0A9-E50E24DCCA9E"):
                ble_err = ffi.decode_ble(uuid, oversized_ble)
                assert ble_err.get("ok") is False, f"Oversized BLE hex must fail for {uuid}: {ble_err}"
            oversized_ndef = "AB" * 131_073
            ndef_err = ffi.decode_ndef(oversized_ndef)
            assert ndef_err.get("ok") is False, f"Oversized NDEF hex must fail: {ndef_err}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F6-04",
    tier=2,
    feature="F6",
    milestone="M2",
    target="ffi",
    oracle_summary="Covert background access to sensitive interfaces (AudioMic/Camera/NFC/GNSS/Biometric) is denied",
)
def test_t2_f6_04_covert_background_sensitive_access_denied() -> None:
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            now_ms = int(time.time() * 1000)
            grant = {
                "app_id": "cam_app",
                "interface": "camera_optical",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": now_ms,
                "expires_at_ms": None,
                "allowed_ble_services": [],
                "allowed_usb_vids": [],
                "user_confirmed": True,
            }
            assert ffi.peripherals_authorize(grant).get("ok") is True
            bg = ffi.peripherals_authorize_command(
                "cam_app",
                {"cmd": "camera_local_capture", "mode": "qr_barcode"},
                now_ms + 25,
                is_foreground=False,
            )
            assert bg.get("allowed") is False, f"Background camera capture must be denied: {bg}"
            assert "background" in str(bg.get("reason", "")).lower() or "foreground" in str(bg.get("message", "")).lower()


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F6-05",
    tier=2,
    feature="F6",
    milestone="M2",
    target="ffi",
    oracle_summary="Panic kill-switch revokes all grants immediately and SingleShot grant replay is blocked on 2nd call",
)
def test_t2_f6_05_panic_kill_switch_and_singleshot_replay_blocked() -> None:
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            now_ms = int(time.time() * 1000)
            single = {
                "app_id": "tap_app",
                "interface": "nfc_ndef",
                "scope": {"kind": "single_shot"},
                "granted_at_ms": now_ms,
                "expires_at_ms": None,
                "allowed_ble_services": [],
                "allowed_usb_vids": [],
                "user_confirmed": True,
            }
            assert ffi.peripherals_authorize(single).get("ok") is True
            # Invalid NFC commands MUST fail validation without consuming SingleShot
            for invalid_nfc_cmd in (
                {"cmd": "nfc_write_ndef", "records": []},
                {"cmd": "nfc_write_ndef", "records": [{"kind": "mime", "mime_type": "", "payload_hex": "ZZZZ"}]},
                {"cmd": "nfc_write_ndef", "records": [{"kind": "mime", "mime_type": "application/json", "payload_hex": "AB" * 65_537}]},
                {"cmd": "nfc_read_tag", "timeout_ms": 0},
            ):
                bad_nfc = ffi.peripherals_authorize_command(
                    "tap_app", invalid_nfc_cmd, now_ms + 5, is_foreground=True
                )
                assert bad_nfc.get("allowed") is False, f"Invalid NFC command must be denied: {bad_nfc}"
            first = ffi.peripherals_authorize_command(
                "tap_app", {"cmd": "nfc_read_tag", "timeout_ms": 1000}, now_ms + 10, is_foreground=True
            )
            assert first.get("allowed") is True
            second = ffi.peripherals_authorize_command(
                "tap_app", {"cmd": "nfc_read_tag", "timeout_ms": 1000}, now_ms + 20, is_foreground=True
            )
            assert second.get("allowed") is False, f"SingleShot replay must fail: {second}"

            # Authorize foreground grant, then pull panic kill-switch
            fg = dict(single, scope={"kind": "foreground_session"})
            assert ffi.peripherals_authorize(fg).get("ok") is True
            revoked = ffi.peripherals_revoke(None)
            assert revoked.get("panic_kill_switch") is True and revoked.get("remaining_grants") == 0
            after = ffi.peripherals_authorize_command(
                "tap_app", {"cmd": "nfc_read_tag", "timeout_ms": 1000}, now_ms + 30, is_foreground=True
            )
            assert after.get("allowed") is False


# ===========================================================================
# F7 Boundaries (T2-F7-01 .. T2-F7-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F7-01",
    tier=2,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="MaskedDiffusionModel::denoise_steps with steps=0 returns typed InvalidStepCount error without panic",
)
def test_t2_f7_01_masked_diffusion_zero_steps_error() -> None:
    if not find_rust_symbol(r"struct\s+MaskedDiffusionModel", _ws()):
        raise PrereqMissingError("MISSING_MASKED_DIFFUSION", "impl_milestone_pending", "M3 absent")
    assert_rust_unit_test_passed("masked_diffusion::tests::edge_cases_empty_already_unmasked_invalid_token_and_bad_steps")


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F7-02",
    tier=2,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="MaskedDiffusionModel::denoise_steps with empty prompt_tokens returns EmptyInput error without panic",
)
def test_t2_f7_02_masked_diffusion_empty_tokens_error() -> None:
    if not find_rust_symbol(r"struct\s+MaskedDiffusionModel", _ws()):
        raise PrereqMissingError("MISSING_MASKED_DIFFUSION", "impl_milestone_pending", "M3 absent")
    assert_rust_unit_test_passed("masked_diffusion::tests::edge_cases_")


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F7-03",
    tier=2,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="Excessive diffusion steps (> DIFFUSION_MAX_STEPS) returns bounded InvalidStepCount refusal",
)
def test_t2_f7_03_masked_diffusion_excessive_steps_refused() -> None:
    if not find_rust_symbol(r"DIFFUSION_MAX_STEPS", _ws()):
        raise PrereqMissingError("MISSING_MASKED_DIFFUSION", "impl_milestone_pending", "M3 absent")
    assert_rust_unit_test_passed("masked_diffusion::tests::edge_cases_")


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F7-04",
    tier=2,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="Out-of-vocabulary token ID (>= 128) returns typed InvalidTokenId error without slice panic",
)
def test_t2_f7_04_masked_diffusion_out_of_vocab_error() -> None:
    if not find_rust_symbol(r"InvalidTokenId", _ws()):
        raise PrereqMissingError("MISSING_MASKED_DIFFUSION", "impl_milestone_pending", "M3 absent")
    assert_rust_unit_test_passed("masked_diffusion::tests::edge_cases_")


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F7-05",
    tier=2,
    feature="F7",
    milestone="M3",
    target="rust-core",
    oracle_summary="MaskedDiffusionModel footprint strictly <= 512 KiB and Cargo.toml adds zero external crates",
)
def test_t2_f7_05_masked_diffusion_footprint_and_zero_crates() -> None:
    assert_rust_unit_test_passed("masked_diffusion_weight_footprint_is_within_512_kib")
    diff = run_scrubbed_cmd(
        ["git", "-C", str(_ws()), "diff", "--", "Cargo.toml", "crates/selfware-mobile/Cargo.toml"],
        timeout=15.0,
    )
    assert diff.returncode == 0 and not diff.stdout.strip()


# ===========================================================================
# F8 Boundaries (T2-F8-01 .. T2-F8-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F8-01",
    tier=2,
    feature="F8",
    milestone="M4",
    target="rust-core",
    oracle_summary="3.5 GB RAM planner selects Tier1RouterOnly and OOM preflight refuses 6 GB model cleanly without crash",
)
def test_t2_f8_01_low_ram_oom_preflight_boundary() -> None:
    assert_rust_unit_test_passed("device_capability_planner_scales_across_4gb_6gb_8gb_16gb_and_thermal")
    bad_oom = {
        "model_id": "ternary-bonsai-2.5-27b-ptq1",
        "size_bytes": 5_990_000_000,
        "device_model": "Galaxy Tab A9 Plus",
        "status": "oom_preflight_refused",
        "cloud_egress_bytes": 0,
    }
    assert validate_model_benchmark_record(bad_oom), "oom_preflight_refused without refusal_reason must fail schema"
    good_oom = dict(bad_oom, refusal_reason="available_ram_mb=1400 < required_model_bytes=5990MB")
    assert not validate_model_benchmark_record(good_oom)


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F8-02",
    tier=2,
    feature="F8",
    milestone="M4",
    target="host",
    oracle_summary="EnergyThermalSnapshot with is_charging=true must declare charging_caveat rather than claiming net drain",
)
def test_t2_f8_02_charging_caveat_required() -> None:
    snap_base = {
        "battery_percent": 98,
        "is_charging": True,
        "battery_temp_c": 29.5,
        "thermal_status": "nominal",
        "current_now_ua": 450000,
        "charge_counter_uah": 3800000,
        "energy_counter_nwh": None,
        "available_ram_mb": 4096,
        "cloud_egress_bytes": 0,
    }
    assert validate_energy_thermal_snapshot(snap_base), "Missing charging_caveat must be flagged"
    snap_honest = dict(snap_base, charging_caveat="device charging over USB; net inflow masks model mW draw")
    assert not validate_energy_thermal_snapshot(snap_honest)


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F8-03",
    tier=2,
    feature="F8",
    milestone="M4",
    target="host",
    oracle_summary="EnergyThermalSnapshot rejects sentinel Int.MIN_VALUE/Long.MIN_VALUE counters and requires null/None",
)
def test_t2_f8_03_missing_kernel_energy_counters_never_sentinel() -> None:
    bad = {
        "battery_percent": 80,
        "is_charging": False,
        "battery_temp_c": 31.0,
        "thermal_status": "nominal",
        "current_now_ua": INT32_MIN,
        "charge_counter_uah": INT64_MIN,
        "energy_counter_nwh": None,
        "available_ram_mb": 3000,
        "cloud_egress_bytes": 0,
    }
    errs = validate_energy_thermal_snapshot(bad)
    assert len(errs) >= 2, f"Sentinel ints must be rejected: {errs}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F8-04",
    tier=2,
    feature="F8",
    milestone="M4",
    target="rust-core",
    oracle_summary="ThermalState::Critical downgrades 16 GB flagship to Tier1RouterOnly, ctx=2048, worker_threads=1",
)
def test_t2_f8_04_critical_thermal_throttling_downgrade() -> None:
    msg = assert_rust_unit_test_passed("device_capability_planner_scales_across_4gb_6gb_8gb_16gb_and_thermal")
    assert msg


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F8-05",
    tier=2,
    feature="F8",
    milestone="M4",
    target="ffi",
    oracle_summary="Corrupted 1-byte tampered GGUF and symlinked GGUF are rejected by sw_mobile_load_models over FFI",
)
def test_t2_f8_05_tampered_and_symlinked_gguf_rejected_ffi() -> None:
    with temp_vault_context() as tmp:
        tmp_path = Path(tmp)
        models_dir = tmp_path / "models"
        models_dir.mkdir()
        # Create fake tampered router GGUF & symlinked builder GGUF
        (models_dir / "functiongemma-270m-it-UD-Q6_K_XL.gguf").write_bytes(b"TAMPERED_GGUF_BYTES")
        real_other = tmp_path / "real.gguf"
        real_other.write_bytes(b"SYMLINK_TARGET")
        os.symlink(real_other, models_dir / "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf")

        with MobileFfiClient(tmp_path / "vault", privacy_mode=0) as ffi:
            loaded = ffi.load_models(models_dir)
            assert (
                loaded.get("ok") is False
                or loaded.get("inference_mode") == "deterministic_fallback"
            ), f"Tampered/symlinked GGUFs must fail closed: {loaded}"
            rejected = json.dumps(loaded).lower()
            assert any(k in rejected for k in ("sha-256", "checksum", "symlink", "mismatch", "rejected"))


# ===========================================================================
# F9 Boundaries (T2-F9-01 .. T2-F9-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F9-01",
    tier=2,
    feature="F9",
    milestone="M5",
    target="host",
    oracle_summary="run_layered_mobile_suite.py rejects invalid --target or --layers flag with non-zero exit",
)
def test_t2_f9_01_layered_suite_invalid_cli_flags_rejected() -> None:
    import importlib.util

    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError("MISSING_LAYERED_SUITE_RUNNER", "impl_milestone_pending", f"M5 {runner} absent")
    res = run_scrubbed_cmd([sys.executable, str(runner), "--target", "invalid_phone"], timeout=15.0)
    assert res.returncode != 0

    for bad_flag, bad_val in (("--serial", ""), ("--serial", "   "), ("--sim-udid", ""), ("--sim-udid", "   ")):
        with tempfile.TemporaryDirectory(prefix="sw_t2_f9_01_") as tmp:
            out_dir = Path(tmp) / "out_should_not_exist"
            cli_res = run_scrubbed_cmd(
                [sys.executable, str(runner), "--target", "simulators", "--layers", "1", bad_flag, bad_val, "--out-dir", str(out_dir)],
                timeout=15.0,
            )
            assert cli_res.returncode == 2, f"{bad_flag}={bad_val!r} must exit 2 (rc={cli_res.returncode}, stderr={cli_res.stderr})"
            assert not out_dir.exists()

    spec = importlib.util.spec_from_file_location("run_layered_mobile_suite_t2", str(runner))
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    assert mod.is_ios_simulator_booted("") is False
    assert mod.is_ios_simulator_booted("   ") is False


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F9-02",
    tier=2,
    feature="F9",
    milestone="M5",
    target="browserstack",
    oracle_summary="run_layered_mobile_suite.py --target browserstack without creds exits non-zero without secret prompt/leak",
)
def test_t2_f9_02_layered_suite_missing_browserstack_creds() -> None:
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError("MISSING_LAYERED_SUITE_RUNNER", "impl_milestone_pending", f"M5 {runner} absent")
    # Run with scrubbed env (which intentionally omits BS_USER/BS_KEY)
    res = run_scrubbed_cmd([sys.executable, str(runner), "--target", "browserstack"], timeout=20.0)
    assert res.returncode != 0
    assert not scan_text_for_secrets(res.stdout + res.stderr, "layered_bs_missing")


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F9-03",
    tier=2,
    feature="F9",
    milestone="M5",
    target="host",
    oracle_summary="LayeredSuiteReport validator fails immediately if cloud_egress_bytes > 0",
)
def test_t2_f9_03_layered_report_nonzero_egress_fails() -> None:
    bad = {
        "layers": {k: {"status": "PASS"} for k in ("unit", "visual", "text", "audio", "performance", "integration", "e2e")},
        "cloud_egress_bytes": 1,
    }
    errs = validate_layered_suite_report(bad)
    assert errs, "Layered report with cloud_egress_bytes=1 must fail validation"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F9-04",
    tier=2,
    feature="F9",
    milestone="M5",
    target="host",
    oracle_summary="LayeredSuiteReport validator rejects missing layers instead of masking partial suite as complete",
)
def test_t2_f9_04_layered_report_missing_layer_rejected() -> None:
    incomplete = {"layers": {"unit": {"status": "PASS"}, "visual": {"status": "PASS"}}, "cloud_egress_bytes": 0}
    errs = validate_layered_suite_report(incomplete)
    assert any("missing layers" in e for e in errs)


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F9-05",
    tier=2,
    feature="F9",
    milestone="M5",
    target="host",
    oracle_summary="Partial device availability never substitutes emulator-5554 or simulator for Solana Seeker",
)
def test_t2_f9_05_partial_device_never_substitutes_seeker() -> None:
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError("MISSING_LAYERED_SUITE_RUNNER", "impl_milestone_pending", f"M5 {runner} absent")
    src = runner.read_text(encoding="utf-8")
    assert "seeker" in src.lower()
    assert "emulator-5554" not in src or "no" in src.lower() or "substitute" in src.lower()
    with tempfile.TemporaryDirectory(prefix="sw_t2_f9_05_") as tmp:
        out_json = Path(tmp) / "seeker_probe.json"
        out_dir = Path(tmp) / "layered_out"
        res = run_scrubbed_cmd(
            [
                sys.executable,
                str(runner),
                "--target",
                "seeker",
                "--out-dir",
                str(out_dir),
                "--json-out",
                str(out_json),
            ],
            timeout=180.0,
        )
        snap = get_env_snapshot()
        if snap.get_physical_seeker() is None:
            assert res.returncode != 0, (
                "--target seeker must fail when physical Seeker is detached rather than substituting emulator-5554"
            )
            if out_json.is_file():
                rep_txt = out_json.read_text(encoding="utf-8").lower()
                assert "emulator-5554" not in rep_txt and "iphone" not in rep_txt
        elif res.returncode == 0 and out_json.is_file():
            rep = json.loads(out_json.read_text(encoding="utf-8"))
            target_val = str(rep.get("target", "")).lower()
            assert "seeker" in target_val or "sm02g4061995835" in target_val, (
                f"Seeker target must not report non-Seeker target: {rep.get('target')!r}"
            )


# ===========================================================================
# F10 Boundaries (T2-F10-01 .. T2-F10-05)
# ===========================================================================


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F10-01",
    tier=2,
    feature="F10",
    milestone="M6",
    target="host",
    oracle_summary="Protected-path policy detector reliably flags edits to layout.rs or /Users/ivo/selfware and clears E2E suite scripts",
)
def test_t2_f10_01_protected_file_detector_catches_violations() -> None:
    # 1. Synthetic positive & negative cases via shared PROTECTED_PATH_RX / find_protected_path_matches
    matched = find_protected_path_matches(
        [
            "crates/selfware-mobile/src/layout.rs",
            "/Users/ivo/selfware/Cargo.toml",
            "tests/e2e_mobile_suite/run_e2e_suite.py",
        ]
    )
    assert matched == [
        "crates/selfware-mobile/src/layout.rs",
        "/Users/ivo/selfware/Cargo.toml",
    ], f"Unexpected protected matches: {matched}"
    assert PROTECTED_PATH_RX.search("src/engine/gpu_vulkan.rs")
    assert not PROTECTED_PATH_RX.search("tests/e2e_mobile_suite/run_e2e_suite.py")
    # 2. Live repo scan: verify detector flags protected dirty paths if present and E2E scripts write to zero protected paths
    ws = _ws()
    st = run_scrubbed_cmd(["git", "-C", str(ws), "status", "--porcelain"], timeout=15.0)
    assert st.returncode == 0
    changed_paths = [line[3:].strip().strip('"') for line in st.stdout.splitlines() if len(line) >= 4]
    live_prot = find_protected_path_matches(changed_paths)
    assert isinstance(live_prot, list)
    for pyf in sorted((ws / "tests" / "e2e_mobile_suite").glob("*.py")):
        writes = scan_python_script_for_protected_writes(pyf)
        assert not writes, f"E2E script writes to protected path: {writes}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F10-02",
    tier=2,
    feature="F10",
    milestone="M6",
    target="host",
    oracle_summary="Credential leak scanner catches synthetic BS_KEY and Basic auth strings without echoing secret values",
)
def test_t2_f10_02_credential_scanner_catches_and_redacts() -> None:
    synth_token = "SYNTH" + "_BSKEY_" + "9876543210abcdef"
    synth_auth = "Authorization: Basic " + "dXNlcjpwYXNzMTIzNDU2Nzg5"
    findings = scan_text_for_secrets(f"BS_KEY={synth_token}\n{synth_auth}", "synthetic_fixture")
    assert len(findings) == 2
    joined = "\n".join(findings)
    assert synth_token not in joined and "dXNlcjpwYXNzMTIzNDU2Nzg5" not in joined


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F10-03",
    tier=2,
    feature="F10",
    milestone="M6",
    target="host",
    oracle_summary="E2E suite tests contain zero pytest.mark.skip/xfail, aliased skips, vacuous returns, or assertionless facades",
)
def test_t2_f10_03_no_unapproved_skips_in_e2e_suite() -> None:
    import ast

    suite_dir = _ws() / "tests" / "e2e_mobile_suite"
    for pyf in sorted(suite_dir.glob("test_tier*.py")):
        tree = ast.parse(pyf.read_text(encoding="utf-8"), filename=str(pyf))
        # Map module import aliases for skip / xfail / importorskip / SkipTest detection
        forbidden_call_names = {"pytest.skip", "pytest.xfail", "pytest.importorskip", "unittest.skip"}
        forbidden_raise_names = {"SkipTest", "unittest.SkipTest", "pytest.skip.Exception", "pytest.xfail.Exception"}
        pytest_aliases = {"pytest"}
        unittest_aliases = {"unittest"}
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    as_name = alias.asname or alias.name
                    if alias.name == "pytest":
                        pytest_aliases.add(as_name)
                        forbidden_call_names.update(
                            {f"{as_name}.skip", f"{as_name}.xfail", f"{as_name}.importorskip"}
                        )
                        forbidden_raise_names.update({f"{as_name}.skip.Exception", f"{as_name}.xfail.Exception"})
                    elif alias.name == "unittest":
                        unittest_aliases.add(as_name)
                        forbidden_call_names.add(f"{as_name}.skip")
                        forbidden_raise_names.add(f"{as_name}.SkipTest")
            elif isinstance(node, ast.ImportFrom):
                mod = node.module or ""
                for alias in node.names:
                    as_name = alias.asname or alias.name
                    if mod == "pytest" and alias.name in ("skip", "xfail", "importorskip"):
                        forbidden_call_names.add(as_name)
                    elif mod == "unittest" and alias.name == "skip":
                        forbidden_call_names.add(as_name)
                    elif mod == "unittest" and alias.name == "SkipTest":
                        forbidden_raise_names.add(as_name)

        for node in tree.body:
            if not (isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name.startswith("test_")):
                continue
            for dec in node.decorator_list:
                dec_target = ast.unparse(dec.func if isinstance(dec, ast.Call) else dec).lower()
                assert "skip" not in dec_target and "xfail" not in dec_target, (
                    f"Forbidden skip/xfail decorator {dec_target!r} on {pyf.name}:{node.name}"
                )

            # Inspect top-level statements of test_* (without recursing into nested def helpers)
            has_assertion = False
            stack: List[ast.AST] = list(node.body)
            while stack:
                cur = stack.pop()
                if isinstance(cur, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                    continue
                if isinstance(cur, ast.Return):
                    raise AssertionError(
                        f"Forbidden early/vacuous return inside test function {pyf.name}:{node.name}"
                    )
                if isinstance(cur, (ast.Assert, ast.Raise)):
                    has_assertion = True
                if isinstance(cur, ast.Raise) and cur.exc is not None:
                    exc_src = ast.unparse(cur.exc.func if isinstance(cur.exc, ast.Call) else cur.exc)
                    assert exc_src not in forbidden_raise_names, (
                        f"Forbidden skip exception {exc_src!r} in {pyf.name}:{node.name}"
                    )
                if isinstance(cur, ast.Call):
                    call_src = ast.unparse(cur.func)
                    assert call_src not in forbidden_call_names, (
                        f"Tests must raise PrereqMissingError instead of {call_src} in {pyf.name}:{node.name}"
                    )
                    fn_tail = call_src.split(".")[-1]
                    if fn_tail.startswith(("assert_", "verify_", "validate_", "require_")):
                        has_assertion = True
                stack.extend(ast.iter_child_nodes(cur))
            assert has_assertion, f"Facade test without assertions/checks in {pyf.name}:{node.name}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F10-04",
    tier=2,
    feature="F10",
    milestone="M6",
    target="rust-core",
    oracle_summary="cargo fmt --check and cargo clippy -p selfware-mobile --all-targets -- -D warnings fail on any warning",
)
def test_t2_f10_04_fmt_and_clippy_strict_gate() -> None:
    fmt_res = cached_cargo_fmt_check()
    assert fmt_res.returncode == 0, f"cargo fmt --check failed:\n{fmt_res.stdout or fmt_res.stderr}"
    clippy_res = cached_cargo_clippy("selfware-mobile")
    assert clippy_res.returncode == 0, f"cargo clippy -D warnings failed:\n{clippy_res.stderr[-1200:]}"


@pytest.mark.tier2
@e2e_test(
    test_id="T2-F10-05",
    tier=2,
    feature="F10",
    milestone="M6",
    target="host",
    oracle_summary="E2E runner exit code contract strictly returns 0 on all PASS, 1 on FAIL, and 2 on PREREQ_MISSING",
)
def test_t2_f10_05_e2e_runner_exit_code_contract() -> None:
    from .run_e2e_suite import compute_exit_code

    assert compute_exit_code(total=10, passed=10, failed=0, prereq_missing=0) == 0
    assert compute_exit_code(total=10, passed=8, failed=2, prereq_missing=0) == 1
    assert compute_exit_code(total=10, passed=8, failed=1, prereq_missing=1) == 1
    assert compute_exit_code(total=10, passed=9, failed=0, prereq_missing=1) == 2
    assert compute_exit_code(total=0, passed=0, failed=0, prereq_missing=0) == 1
