"""Tier 3: 12 cross-feature pairwise E2E tests (T3-01 .. T3-12)."""

from __future__ import annotations

import json
import sys
import tempfile
import time
from pathlib import Path

import pytest

from .harness import (
    MobileFfiClient,
    PrereqMissingError,
    assert_cargo_test_target_case_passed,
    assert_rust_unit_test_passed,
    cached_cargo_clippy,
    cached_cargo_fmt_check,
    cached_cargo_test_lib,
    cached_gradle_compile_android_test,
    cached_gradle_unit_test,
    cached_swift_test,
    e2e_test,
    find_rust_symbol,
    get_env_snapshot,
    run_cargo_example,
    run_scrubbed_cmd,
    temp_vault_context,
    verify_android_voice_casting_contract,
    verify_ios_voice_casting_contract,
)
from .schemas import validate_device_service_map, validate_layered_suite_report, validate_model_benchmark_record


def _ws() -> Path:
    return Path(get_env_snapshot().workspace_root)


@pytest.mark.tier3
@e2e_test(
    test_id="T3-01",
    tier=3,
    feature="F1+F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="F1+F4: Solana Seeker DeviceServiceMap feeds build_phone_tooling_prompt with accurate mapped tools",
)
def test_t3_01_f1_f4_seeker_map_to_phone_tooling_prompt() -> None:
    cap_dir = _ws() / "benchmarks" / "mobile" / "capability_maps"
    if not cap_dir.is_dir():
        raise PrereqMissingError("MISSING_CAPABILITY_MAPS", "impl_milestone_pending", "M1 capability maps absent")
    if not find_rust_symbol(r"fn\s+build_phone_tooling_prompt", _ws()):
        raise PrereqMissingError("MISSING_BUILD_PHONE_TOOLING_PROMPT", "impl_milestone_pending", "M2 prompt builder absent")
    seeker_maps = [
        p
        for p in sorted(cap_dir.glob("*.json"))
        if "seeker" in p.name.lower() and not p.name.endswith("_usb_status.json")
    ]
    assert seeker_maps, "Expected Solana Seeker capability map JSON"
    for sm in seeker_maps:
        assert not validate_device_service_map(json.loads(sm.read_text(encoding="utf-8")), require_seeker_identity=True)
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "m1_real_seeker_and_emulator_json_and_inventory_with_device_id_parse_cleanly",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_solana_seeker_and_legacy_saga_alias_prompts_name_seeker_accurately",
    )


@pytest.mark.tier3
@e2e_test(
    test_id="T3-02",
    tier=3,
    feature="F2+F4",
    milestone="M2",
    target="rust-core",
    oracle_summary="F2+F4: iOS vs Android DeviceServiceMap restricts USB/NFC in generated iOS prompt vs Android prompt",
)
def test_t3_02_f2_f4_cross_platform_prompt_restrictions() -> None:
    if not find_rust_symbol(r"fn\s+build_phone_tooling_prompt", _ws()):
        raise PrereqMissingError("MISSING_BUILD_PHONE_TOOLING_PROMPT", "impl_milestone_pending", "M2 prompt builder absent")
    cap_dir = _ws() / "benchmarks" / "mobile" / "capability_maps"
    if cap_dir.is_dir():
        maps = [
            json.loads(p.read_text(encoding="utf-8"))
            for p in sorted(cap_dir.glob("*.json"))
            if not p.name.endswith("_usb_status.json")
        ]
        ios_maps = [m for m in maps if str(m.get("platform", "")).startswith("ios")]
        and_maps = [m for m in maps if str(m.get("platform", "")).startswith("android")]
        assert ios_maps and and_maps, "Expected both iOS and Android capability maps"
        for m in ios_maps + and_maps:
            errs = validate_device_service_map(m)
            assert not errs, errs
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_iphone_and_simulator_prompts_surface_apple_restrictions_and_limits",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f4_solana_seeker_and_legacy_saga_alias_prompts_name_seeker_accurately",
    )


@pytest.mark.tier3
@e2e_test(
    test_id="T3-03",
    tier=3,
    feature="F1+F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="F1+F6: Seeker capability map + Seed Vault / USB request yields permission guide and fails closed unconfirmed",
)
def test_t3_03_f1_f6_seeker_permission_guide_and_safe_policy() -> None:
    if not find_rust_symbol(r"fn\s+permission_guide_for_task", _ws()) or not find_rust_symbol(r"enum\s+SafePolicyDecision", _ws()):
        raise PrereqMissingError("MISSING_M2_SAFE_POLICY", "impl_milestone_pending", "M2 permission_guide_for_task/SafePolicyDecision absent")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_disclaimer_and_permission_guides_cover_seeker_iphone_and_simulator",
    )
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            now_ms = int(time.time() * 1000)
            denied = ffi.peripherals_authorize(
                {
                    "app_id": "seed_vault_unconfirmed",
                    "interface": "biometric_hsm",
                    "scope": {"kind": "single_shot"},
                    "granted_at_ms": now_ms,
                    "expires_at_ms": None,
                    "allowed_ble_services": [],
                    "allowed_usb_vids": [],
                    "user_confirmed": False,
                }
            )
            assert denied.get("ok") is False, f"Unconfirmed biometric_hsm grant must fail closed: {denied}"


@pytest.mark.tier3
@e2e_test(
    test_id="T3-04",
    tier=3,
    feature="F4+F5",
    milestone="M2",
    target="host",
    oracle_summary="F4+F5: STT/TTS readiness + Tier-1 voice casting + short-sentence BackgroundProgress -> ExplicitUserReadRequest transition",
)
def test_t3_04_f4_f5_stt_tts_and_voice_ux_modes() -> None:
    if not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError("MISSING_VOICE_RESPONSE_PROMPT", "impl_milestone_pending", "M2 build_voice_response_prompt absent")
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0
    gradle_res = cached_gradle_unit_test()
    assert gradle_res.returncode == 0
    verify_ios_voice_casting_contract(_ws(), swift_res=swift_res)
    verify_android_voice_casting_contract(_ws(), gradle_res=gradle_res)
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )


@pytest.mark.tier3
@e2e_test(
    test_id="T3-05",
    tier=3,
    feature="F5+F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="F5+F6: Creative voice morph succeeds with short acks while unconfirmed vault deletion blocks with disclaimer",
)
def test_t3_05_f5_f6_voice_ux_plus_sacred_space_policy() -> None:
    if not find_rust_symbol(r"enum\s+SafePolicyDecision", _ws()) or not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError("MISSING_M2_POLICY_OR_VOICE", "impl_milestone_pending", "M2 voice/safe-policy APIs absent")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_sacred_space_safe_policy_rubric_preserves_sandbox_and_blocks_damage",
    )
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            v1 = ffi.voice_command("Build a creative neon timer in the sandbox")
            assert v1.get("ok") is True, f"Creative sandbox morph failed: {v1}"
            now_ms = int(time.time() * 1000)
            denied = ffi.peripherals_authorize(
                {
                    "app_id": "vault_gate",
                    "interface": "biometric_hsm",
                    "scope": {"kind": "single_shot"},
                    "granted_at_ms": now_ms,
                    "expires_at_ms": None,
                    "allowed_ble_services": [],
                    "allowed_usb_vids": [],
                    "user_confirmed": False,
                }
            )
            assert denied.get("ok") is False, f"Unconfirmed biometric_hsm must fail closed: {denied}"


@pytest.mark.tier3
@e2e_test(
    test_id="T3-06",
    tier=3,
    feature="F8+F9",
    milestone="M5",
    target="host",
    oracle_summary="F8+F9: 7-layer suite embeds real EnergyThermalSnapshot, tok/s, peak_rss_mb, and 0 B egress",
)
def test_t3_06_f8_f9_energy_telemetry_in_layered_suite() -> None:
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError("MISSING_LAYERED_SUITE_RUNNER", "impl_milestone_pending", f"M5 {runner} absent")
    with tempfile.TemporaryDirectory(prefix="sw_t306_") as tmp:
        out_dir = Path(tmp) / "layered_out"
        out_json = Path(tmp) / "layered.json"
        res = run_scrubbed_cmd(
            [
                sys.executable,
                str(runner),
                "--target",
                "local",
                "--layers",
                "5,6",
                "--out-dir",
                str(out_dir),
                "--json-out",
                str(out_json),
            ],
            timeout=240.0,
        )
        assert res.returncode == 0, (
            f"T3-06 layered suite failed (rc={res.returncode}):\n"
            f"--- stdout ---\n{res.stdout[-1000:]}\n--- stderr ---\n{res.stderr[-1000:]}"
        )
        errs = validate_layered_suite_report(
            json.loads(out_json.read_text(encoding="utf-8")),
            expected_layers=("performance", "integration"),
        )
        assert not errs, errs


@pytest.mark.tier3
@e2e_test(
    test_id="T3-07",
    tier=3,
    feature="F7+JEPA",
    milestone="M3",
    target="rust-core",
    oracle_summary="F7+JEPA: Both JEPA (<=128 KiB) and MaskedDiffusion (<=512 KiB) run at d=128 with 0 AR decode tokens",
)
def test_t3_07_f7_jepa_vs_masked_diffusion_d128() -> None:
    assert_rust_unit_test_passed("jepa_weight_footprint_is_strictly_under_128_kib")
    assert_rust_unit_test_passed("masked_diffusion_weight_footprint_is_within_512_kib")
    res = run_cargo_example(
        "masked_diffusion_bench",
        [],
        release=True,
        timeout=600.0,
        cache_key=("masked_diffusion_bench",),
    )
    assert res.returncode == 0, f"masked_diffusion_bench failed:\n{res.stderr}"


@pytest.mark.tier3
@e2e_test(
    test_id="T3-08",
    tier=3,
    feature="F2+F6",
    milestone="M2",
    target="rust-core",
    oracle_summary="F2+F6: iOS vs Android constraint propagation in permission_guide_for_task for NFC & ambient light",
)
def test_t3_08_f2_f6_ios_android_permission_guide_asymmetry() -> None:
    if not find_rust_symbol(r"fn\s+permission_guide_for_task", _ws()):
        raise PrereqMissingError("MISSING_PERMISSION_GUIDE_FN", "impl_milestone_pending", "M2 permission_guide_for_task absent")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_disclaimer_and_permission_guides_cover_seeker_iphone_and_simulator",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_and_f6_adversarial_regressions_hold",
    )


@pytest.mark.tier3
@e2e_test(
    test_id="T3-09",
    tier=3,
    feature="F3+F9",
    milestone="M5",
    target="host",
    oracle_summary="F3+F9: Non-Compose HardwareProbeInstrumentedTest integrates cleanly into 7-layer runner",
)
def test_t3_09_f3_f9_non_compose_probe_in_layered_runner() -> None:
    probe_kt = _ws() / "mobile" / "android" / "SelfwareSubstrate" / "app" / "src" / "androidTest" / "java" / "design" / "selfware" / "substrate" / "HardwareProbeInstrumentedTest.kt"
    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not probe_kt.is_file() or not runner.is_file():
        raise PrereqMissingError("MISSING_F3_OR_M5_RUNNER", "impl_milestone_pending", "HardwareProbeInstrumentedTest.kt or run_layered_mobile_suite.py absent")
    assert "createAndroidComposeRule" not in probe_kt.read_text(encoding="utf-8")
    assert "HardwareProbeInstrumentedTest" in runner.read_text(encoding="utf-8")
    assert cached_gradle_compile_android_test().returncode == 0


@pytest.mark.tier3
@e2e_test(
    test_id="T3-10",
    tier=3,
    feature="F6+F8",
    milestone="M4",
    target="ffi",
    oracle_summary="F6+F8: SovereignDeviceOnly maintains 0 B cloud egress across model load, voice routing, and preflight refusal",
)
def test_t3_10_f6_f8_sovereign_egress_zero_across_neural_and_voice() -> None:
    with temp_vault_context() as tmp:
        tmp_path = Path(tmp)
        models_dir = tmp_path / "empty_models"
        models_dir.mkdir()
        with MobileFfiClient(tmp_path / "vault", privacy_mode=0) as ffi:
            ffi.load_models(models_dir)
            cmd = ffi.voice_command("Become a private hydration tracker with daily goal slider")
            assert cmd.get("ok") is True
            ledger = ffi.privacy_ledger()
            ledger_data = ledger.get("ledger", ledger)
            assert ledger_data.get("cloud_bytes_sent") == 0
            assert ledger_data.get("lan_bytes_sent") == 0
            assert ledger.get("airgapped") is True or ledger_data.get("airgap_verified") is True


@pytest.mark.tier3
@e2e_test(
    test_id="T3-11",
    tier=3,
    feature="F8+F5",
    milestone="M4",
    target="rust-core",
    oracle_summary="F8+F5: ThermalState::Critical / OOM preflight downgrade pairs with concise short-sentence voice notice",
)
def test_t3_11_f8_f5_thermal_oom_refusal_plus_short_voice_ux() -> None:
    assert_rust_unit_test_passed("device_capability_planner_scales_across_4gb_6gb_8gb_16gb_and_thermal")
    if not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError("MISSING_VOICE_RESPONSE_PROMPT", "impl_milestone_pending", "M2 build_voice_response_prompt absent")
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            bm = ffi.benchmark_model(
                {
                    "model_id": "ternary-bonsai-2.5-27b-ptq1",
                    "device_model": "Constrained 3.5GB Phone",
                    "platform": "android",
                    "total_ram_mb": 3584,
                    "available_ram_mb": 2048,
                }
            )
            assert bm.get("ok") is True, f"benchmark_model FFI failed: {bm}"
            rec = bm.get("record", bm)
            assert rec.get("status") == "oom_preflight_refused", f"Expected oom_preflight_refused, got {rec}"
            assert rec.get("prefill_tps") is None and rec.get("decode_tps") is None
            errs = validate_model_benchmark_record(rec)
            assert not errs, f"FFI OOM benchmark record invalid: {errs}"


@pytest.mark.tier3
@e2e_test(
    test_id="T3-12",
    tier=3,
    feature="F7+F10",
    milestone="M3",
    target="rust-core",
    oracle_summary="F7+F10: Masked-diffusion crate passes cargo fmt --check, clippy -D warnings, lib tests, and zero-new-crate check",
)
def test_t3_12_f7_f10_masked_diffusion_ci_and_crate_hygiene() -> None:
    assert cached_cargo_fmt_check().returncode == 0
    assert cached_cargo_clippy("selfware-mobile").returncode == 0
    res, _ = cached_cargo_test_lib()
    assert res.returncode == 0
    assert_rust_unit_test_passed("masked_diffusion::tests::")
    diff = run_scrubbed_cmd(
        ["git", "-C", str(_ws()), "diff", "--", "Cargo.toml", "crates/selfware-mobile/Cargo.toml"],
        timeout=15.0,
    )
    assert diff.returncode == 0 and not diff.stdout.strip()
